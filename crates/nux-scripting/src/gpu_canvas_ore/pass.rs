//! ScriptedGPURenderPass command dispatch from lua_gpu.cpp.
use super::pipeline::{BindGroup, Pipeline};
use super::*;
use crate::luau::FromLua;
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
pub(super) struct HeldCharges(std::collections::BTreeMap<usize, GpuCharge>);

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
        self.held.0.entry(key).or_insert_with(|| Rc::clone(charge));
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
pub(super) fn install_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    install_method_table_tag(
        vm,
        userdata_tags::ORE_PASS,
        &[
            ("setPipeline", ore_pass_set_pipeline as HostFn),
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
        ],
        &[("__namecall", ore_pass_namecall)],
    )
}

fn check_pass(ctx: &mut HostCtx<'_>) -> std::result::Result<Rc<RefCell<Pass>>, HostError> {
    check_tagged_userdata::<Pass>(ctx, 1, userdata_tags::ORE_PASS, "GPURenderPass")
}

fn ore_pass_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"setPipeline" => ore_pass_set_pipeline(ctx),
        b"setVertexBuffer" => ore_pass_set_vertex_buffer(ctx),
        b"setIndexBuffer" => ore_pass_set_index_buffer(ctx),
        b"setBindGroup" => ore_pass_set_bind_group(ctx),
        b"setViewport" => ore_pass_set_viewport(ctx),
        b"setScissorRect" => ore_pass_set_scissor_rect(ctx),
        b"setStencilReference" => ore_pass_set_stencil_reference(ctx),
        b"setBlendColor" => ore_pass_set_blend_color(ctx),
        b"draw" => ore_pass_draw(ctx),
        b"drawIndexed" => ore_pass_draw_indexed(ctx),
        b"finish" => ore_pass_finish(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of GPURenderPass",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn ore_pass_set_pipeline(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let data = ctx.value(2)?;
    with_lent_lua_result(ctx, |lua| {
        let mut this = crate::SafeRefCell::safe_borrow_mut(&*cell)?;
        let this = &mut *this;
        if !this.validate()? {
            return Ok(());
        }
        let data = AnyUserData::from_lua(lua.from_vm_value(data)?, lua)?;
        let pipeline = data.borrow::<Pipeline>()?;
        if pipeline.sample_count != this.sample_count {
            return Err(Error::runtime(format!(
                "pipeline sampleCount ({}) does not match render pass sampleCount ({}) — recreate the pipeline with matching sampleCount",
                pipeline.sample_count, this.sample_count
            )));
        }
        let context = context(lua)?;
        crate::SafeRefCell::safe_borrow(&*context)?.clearLastError();
        if let Some(pass) = this.pass() {
            pass.setPipeline(Some(&pipeline.resource));
        }
        if let Some(groups) = this.deferred_bind_groups.as_mut()
            && let Some(pass) = this.pass.as_deref_mut()
        {
            groups.flush(pass);
        }
        let error = crate::SafeRefCell::safe_borrow(&*context)?.lastError();
        if !error.is_empty() {
            return Err(Error::runtime(format!("setPipeline: {error}")));
        }
        this.draw_bindings.setPipeline(Some(&pipeline.resource));
        this.pipeline_set = true;
        Ok(())
    })?;
    Ok(0)
}

fn ore_pass_set_vertex_buffer(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let slot_val = ctx.value(2)?;
    let data_val = ctx.value(3)?;
    with_lent_lua_result(ctx, |lua| {
        let mut this = crate::SafeRefCell::safe_borrow_mut(&*cell)?;
        let this = &mut *this;
        if !this.validate()? {
            return Ok(());
        }
        let slot = u32::from_lua(lua.from_vm_value(slot_val)?, lua)?;
        if slot >= kMaxVertexBufferSlots {
            return Err(Error::runtime(vertex_slot_range_message(
                kMaxVertexBufferSlots - 1,
                slot,
            )));
        }
        let data = AnyUserData::from_lua(lua.from_vm_value(data_val)?, lua)?;
        let buffer = data.borrow::<Buffer>()?;
        if let Some(pass) = this.pass() {
            pass.setVertexBuffer(slot, Some(&buffer.resource), 0);
        }
        this.hold(&buffer.charge);
        Ok(())
    })?;
    Ok(0)
}

fn ore_pass_set_index_buffer(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let data_val = ctx.value(2)?;
    let format_val = ctx.value(3)?;
    with_lent_lua_result(ctx, |lua| {
        let mut this = crate::SafeRefCell::safe_borrow_mut(&*cell)?;
        let this = &mut *this;
        if !this.validate()? {
            return Ok(());
        }
        let data = AnyUserData::from_lua(lua.from_vm_value(data_val)?, lua)?;
        let buffer = data.borrow::<Buffer>()?;
        let format = string_value(lua, lua.from_vm_value(format_val)?)?;
        if let Some(pass) = this.pass() {
            pass.setIndexBuffer(
                Some(&buffer.resource),
                if format.as_deref() == Some("uint32") {
                    IndexFormat::uint32
                } else {
                    IndexFormat::uint16
                },
                0,
            );
        }
        this.hold(&buffer.charge);
        Ok(())
    })?;
    Ok(0)
}

fn ore_pass_set_bind_group(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let group_val = ctx.value(2)?;
    let data_val = ctx.value(3)?;
    let offsets_val = ctx.value(4)?;
    with_lent_lua_result(ctx, |lua| {
        let mut this = crate::SafeRefCell::safe_borrow_mut(&*cell)?;
        if !this.validate()? {
            return Ok(());
        }
        let group = u32::from_lua(lua.from_vm_value(group_val)?, lua)?;
        let data = AnyUserData::from_lua(lua.from_vm_value(data_val)?, lua)?;
        let bg_cell = data.shared_cell::<BindGroup>()?;
        BindGroup::follow_cell(lua, &bg_cell)?;
        let bg = crate::SafeRefCell::safe_borrow(&*bg_cell)?;
        let offsets = lua.from_vm_value(offsets_val)?;
        let mut values = Vec::new();
        if let Value::Table(offsets) = offsets {
            if offsets.raw_len() > kMaxDynamicOffsets as usize {
                return Err(Error::runtime(format!(
                    "setBindGroup: dynamicOffsets count {} exceeds maximum of {kMaxDynamicOffsets}",
                    offsets.raw_len()
                )));
            }
            for index in 1..=offsets.raw_len() {
                let offset = number_value(lua, offsets.raw_get::<Value>(index)?, 0.0)? as u32;
                values.push(offset);
            }
        }
        let context = RendererBindings::for_lua(lua).and_then(|bindings| bindings.ore_context());
        let borrowed_context = context
            .as_ref()
            .map(|ctx| crate::SafeRefCell::safe_borrow(&**ctx))
            .transpose()?;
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
                return Err(Error::runtime(message));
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
            return Ok(());
        }
        if let Some(context) = context.as_ref() {
            crate::SafeRefCell::safe_borrow(&**context)?.clearLastError();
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
            let error = crate::SafeRefCell::safe_borrow(&**context)?.lastError();
            if !error.is_empty() {
                return Err(Error::runtime(format!("setBindGroup: {error}")));
            }
        }
        this.draw_bindings.setBindGroup(group, Some(&bg.resource));
        this.hold_group(&bg);
        Ok(())
    })?;
    Ok(0)
}

fn ore_pass_set_viewport(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let x_val = ctx.value(2)?;
    let y_val = ctx.value(3)?;
    let w_val = ctx.value(4)?;
    let h_val = ctx.value(5)?;
    with_lent_lua_result(ctx, |lua| {
        let mut this = crate::SafeRefCell::safe_borrow_mut(&*cell)?;
        let this = &mut *this;
        if !this.validate()? {
            return Ok(());
        }
        let x = f32::from_lua(lua.from_vm_value(x_val)?, lua)?;
        let y = f32::from_lua(lua.from_vm_value(y_val)?, lua)?;
        let w = f32::from_lua(lua.from_vm_value(w_val)?, lua)?;
        let h = f32::from_lua(lua.from_vm_value(h_val)?, lua)?;
        if let Some(pass) = this.pass() {
            pass.setViewport(x, y, w, h, 0.0, 1.0);
        }
        Ok(())
    })?;
    Ok(0)
}

fn ore_pass_set_scissor_rect(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let x_val = ctx.value(2)?;
    let y_val = ctx.value(3)?;
    let w_val = ctx.value(4)?;
    let h_val = ctx.value(5)?;
    with_lent_lua_result(ctx, |lua| {
        let mut this = crate::SafeRefCell::safe_borrow_mut(&*cell)?;
        let this = &mut *this;
        if !this.validate()? {
            return Ok(());
        }
        let x = u32::from_lua(lua.from_vm_value(x_val)?, lua)?;
        let y = u32::from_lua(lua.from_vm_value(y_val)?, lua)?;
        let w = u32::from_lua(lua.from_vm_value(w_val)?, lua)?;
        let h = u32::from_lua(lua.from_vm_value(h_val)?, lua)?;
        if let Some(pass) = this.pass() {
            pass.setScissorRect(x, y, w, h);
        }
        Ok(())
    })?;
    Ok(0)
}

fn ore_pass_set_stencil_reference(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let value = ctx.value(2)?;
    with_lent_lua_result(ctx, |lua| {
        let mut this = crate::SafeRefCell::safe_borrow_mut(&*cell)?;
        let this = &mut *this;
        if !this.validate()? {
            return Ok(());
        }
        let value = u32::from_lua(lua.from_vm_value(value)?, lua)?;
        if let Some(pass) = this.pass() {
            pass.setStencilReference(value);
        }
        Ok(())
    })?;
    Ok(0)
}

fn ore_pass_set_blend_color(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let r_val = ctx.value(2)?;
    let g_val = ctx.value(3)?;
    let b_val = ctx.value(4)?;
    let a_val = ctx.value(5)?;
    with_lent_lua_result(ctx, |lua| {
        let mut this = crate::SafeRefCell::safe_borrow_mut(&*cell)?;
        let this = &mut *this;
        if !this.validate()? {
            return Ok(());
        }
        let r = f32::from_lua(lua.from_vm_value(r_val)?, lua)?;
        let g = f32::from_lua(lua.from_vm_value(g_val)?, lua)?;
        let b = f32::from_lua(lua.from_vm_value(b_val)?, lua)?;
        let a = f32::from_lua(lua.from_vm_value(a_val)?, lua)?;
        if let Some(pass) = this.pass() {
            pass.setBlendColor(r, g, b, a);
        }
        Ok(())
    })?;
    Ok(0)
}

fn ore_pass_draw(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let count_val = ctx.value(2)?;
    let instances_val = ctx.value(3)?;
    let first_val = ctx.value(4)?;
    let first_instance_val = ctx.value(5)?;
    with_lent_lua_result(ctx, |lua| {
        let mut this = crate::SafeRefCell::safe_borrow_mut(&*cell)?;
        let this = &mut *this;
        if !this.validate()? {
            return Ok(());
        }
        this.require_pipeline()?;
        let count = u32::from_lua(lua.from_vm_value(count_val)?, lua)?;
        let instances = number_value(lua, lua.from_vm_value(instances_val)?, 1.0)? as u32;
        let first = number_value(lua, lua.from_vm_value(first_val)?, 0.0)? as u32;
        let first_instance = number_value(lua, lua.from_vm_value(first_instance_val)?, 0.0)? as u32;
        let context = context(lua)?;
        let ctx = crate::SafeRefCell::safe_borrow(&*context)?;
        if first_instance > 0 && ctx.featuresKnown() && !ctx.features().drawBaseInstance {
            return Err(Error::runtime(first_instance_message(
                "draw",
                first_instance,
            )));
        }
        drop(ctx);
        if let Some(pass) = this.pass() {
            pass.draw(count, instances, first, first_instance);
        }
        this.draw_call_count = this.draw_call_count.wrapping_add(1);
        Ok(())
    })?;
    Ok(0)
}

fn ore_pass_draw_indexed(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let count_val = ctx.value(2)?;
    let instances_val = ctx.value(3)?;
    let first_val = ctx.value(4)?;
    let base_val = ctx.value(5)?;
    let first_instance_val = ctx.value(6)?;
    with_lent_lua_result(ctx, |lua| {
        let mut this = crate::SafeRefCell::safe_borrow_mut(&*cell)?;
        let this = &mut *this;
        if !this.validate()? {
            return Ok(());
        }
        this.require_pipeline()?;
        let count = u32::from_lua(lua.from_vm_value(count_val)?, lua)?;
        let instances = number_value(lua, lua.from_vm_value(instances_val)?, 1.0)? as u32;
        let first = number_value(lua, lua.from_vm_value(first_val)?, 0.0)? as u32;
        let base = number_value(lua, lua.from_vm_value(base_val)?, 0.0)? as i32;
        let first_instance = number_value(lua, lua.from_vm_value(first_instance_val)?, 0.0)? as u32;
        let context = context(lua)?;
        let ctx = crate::SafeRefCell::safe_borrow(&*context)?;
        if ctx.featuresKnown() && !ctx.features().drawBaseInstance {
            if base != 0 {
                return Err(Error::runtime(base_vertex_message("drawIndexed", base)));
            }
            if first_instance > 0 {
                return Err(Error::runtime(first_instance_message(
                    "drawIndexed",
                    first_instance,
                )));
            }
        }
        drop(ctx);
        if let Some(pass) = this.pass() {
            pass.drawIndexed(count, instances, first, base, first_instance);
        }
        this.draw_call_count = this.draw_call_count.wrapping_add(1);
        Ok(())
    })?;
    Ok(0)
}

fn ore_pass_finish(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    with_lent_vm_result(ctx, || {
        let mut this = borrow_tagged_mut(&cell, "GPURenderPass")?;
        if this.validate().map_err(Error::into_host)?
            && let Some(pass) = this.pass()
        {
            pass.finish();
        }
        this.finished = true;
        this.draw_bindings = DrawBindings::default();
        Ok(())
    })?;
    Ok(0)
}
