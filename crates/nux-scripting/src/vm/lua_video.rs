//! Nuxie-owned video properties. Luau never owns a decoder or source acquisition.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{AnyUserData, Error, Lua, Result, with_lent_vm_result};

use super::userdata_tags::{
    self, HostFn, borrow_tagged, check_tagged_userdata, get_arg, install_method_table_tag,
};

struct VideoControllerTagInstalled;

fn ensure_video_controller_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<VideoControllerTagInstalled>().is_some() {
        return Ok(());
    }
    install_method_table_tag(
        vm,
        userdata_tags::VIDEO_CONTROLLER,
        &[
            ("duration", video_duration as HostFn),
            ("play", video_play),
            ("pause", video_pause),
            ("seek", video_seek),
            ("setRate", video_set_rate),
            ("setVolume", video_set_volume),
            ("setMuted", video_set_muted),
            ("setLooping", video_set_looping),
            ("setLoopRange", video_set_loop_range),
            ("image", video_image),
            ("caption", video_caption),
            ("position", video_position),
            ("state", video_state),
            ("isResourceLimited", video_is_resource_limited),
            ("wantsPlay", video_wants_play),
            ("nextEvent", video_next_event),
        ],
        &[("__namecall", video_namecall)],
    )?;
    vm.set_app_data(VideoControllerTagInstalled);
    Ok(())
}

pub(super) fn create_video_controller_userdata(
    lua: &Lua,
    controller: ScriptVideoControllerUserData,
) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_video_controller_tag(vm).map_err(Error::from))?;
    lua.create_tagged_userdata(controller, userdata_tags::VIDEO_CONTROLLER)
}

pub(super) struct ScriptVideoControllerUserData {
    controller: Rc<dyn nux_runtime::ScriptVideoController>,
    alive: Rc<Cell<bool>>,
    needs_update: Rc<Cell<bool>>,
}

impl ScriptVideoControllerUserData {
    pub(super) fn new(
        controller: Rc<dyn nux_runtime::ScriptVideoController>,
        alive: Rc<Cell<bool>>,
        needs_update: Rc<Cell<bool>>,
    ) -> Self {
        Self {
            controller,
            alive,
            needs_update,
        }
    }
}

fn check_video(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptVideoControllerUserData>>, HostError> {
    check_tagged_userdata::<ScriptVideoControllerUserData>(
        ctx,
        1,
        userdata_tags::VIDEO_CONTROLLER,
        "VideoController",
    )
}

type LiveVideoController = (Rc<dyn nux_runtime::ScriptVideoController>, Rc<Cell<bool>>);

fn extract_live_controller(
    ctx: &mut HostCtx<'_>,
    cell: &Rc<RefCell<ScriptVideoControllerUserData>>,
) -> std::result::Result<LiveVideoController, HostError> {
    let (controller, alive, needs_update) = {
        let this = borrow_tagged(cell, "VideoController")?;
        (
            Rc::clone(&this.controller),
            Rc::clone(&this.alive),
            Rc::clone(&this.needs_update),
        )
    };
    if !alive.get() {
        let _ = with_lent_vm_result(ctx, || {
            drop(controller);
            Ok(())
        });
        return Err(HostError::new("video context has been disposed"));
    }
    let controller_alive = with_lent_vm_result(ctx, || Ok(controller.is_alive()))?;
    if !controller_alive {
        let _ = with_lent_vm_result(ctx, || {
            drop(controller);
            Ok(())
        });
        return Err(HostError::new("video occurrence is unavailable"));
    }
    Ok((controller, needs_update))
}

fn video_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"duration" => video_duration(ctx),
        b"play" => video_play(ctx),
        b"pause" => video_pause(ctx),
        b"seek" => video_seek(ctx),
        b"setRate" => video_set_rate(ctx),
        b"setVolume" => video_set_volume(ctx),
        b"setMuted" => video_set_muted(ctx),
        b"setLooping" => video_set_looping(ctx),
        b"setLoopRange" => video_set_loop_range(ctx),
        b"image" => video_image(ctx),
        b"caption" => video_caption(ctx),
        b"position" => video_position(ctx),
        b"state" => video_state(ctx),
        b"isResourceLimited" => video_is_resource_limited(ctx),
        b"wantsPlay" => video_wants_play(ctx),
        b"nextEvent" => video_next_event(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of VideoController",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn video_duration(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let (controller, _) = extract_live_controller(ctx, &cell)?;
    let value = with_lent_vm_result(ctx, move || Ok(controller.duration()))?;
    ctx.push(value)?;
    Ok(1)
}

fn video_play(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let (controller, needs_update) = extract_live_controller(ctx, &cell)?;
    with_lent_vm_result(ctx, move || {
        controller.play();
        Ok(())
    })?;
    needs_update.set(true);
    Ok(0)
}

fn video_pause(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let (controller, needs_update) = extract_live_controller(ctx, &cell)?;
    with_lent_vm_result(ctx, move || {
        controller.pause();
        Ok(())
    })?;
    needs_update.set(true);
    Ok(0)
}

fn video_seek(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let seconds = get_arg::<f64>(ctx, 2)?;
    let (controller, needs_update) = extract_live_controller(ctx, &cell)?;
    with_lent_vm_result(ctx, move || {
        controller.seek(seconds);
        Ok(())
    })?;
    needs_update.set(true);
    Ok(0)
}

fn video_set_rate(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let rate = get_arg::<f32>(ctx, 2)?;
    let (controller, needs_update) = extract_live_controller(ctx, &cell)?;
    with_lent_vm_result(ctx, move || {
        controller.set_rate(rate);
        Ok(())
    })?;
    needs_update.set(true);
    Ok(0)
}

fn video_set_volume(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let volume = get_arg::<f32>(ctx, 2)?;
    let (controller, needs_update) = extract_live_controller(ctx, &cell)?;
    with_lent_vm_result(ctx, move || {
        controller.set_volume(volume);
        Ok(())
    })?;
    needs_update.set(true);
    Ok(0)
}

fn video_set_muted(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let muted = get_arg::<bool>(ctx, 2)?;
    let (controller, needs_update) = extract_live_controller(ctx, &cell)?;
    with_lent_vm_result(ctx, move || {
        controller.set_muted(muted);
        Ok(())
    })?;
    needs_update.set(true);
    Ok(0)
}

fn video_set_looping(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let enabled = get_arg::<bool>(ctx, 2)?;
    let (controller, needs_update) = extract_live_controller(ctx, &cell)?;
    with_lent_vm_result(ctx, move || {
        controller.set_looping(enabled);
        Ok(())
    })?;
    needs_update.set(true);
    Ok(0)
}

fn video_set_loop_range(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let start = get_arg::<f64>(ctx, 2)?;
    let end = get_arg::<f64>(ctx, 3)?;
    let (controller, needs_update) = extract_live_controller(ctx, &cell)?;
    with_lent_vm_result(ctx, move || {
        controller.set_loop_range(start, end);
        Ok(())
    })?;
    needs_update.set(true);
    Ok(0)
}

fn video_image(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let (controller, _) = extract_live_controller(ctx, &cell)?;
    let image = super::lua_image::create_scripted_image_vm(
        ctx,
        super::lua_image::ScriptedImage::from_video_controller(controller),
    )?;
    ctx.push(image)?;
    Ok(1)
}

fn video_caption(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let (controller, _) = extract_live_controller(ctx, &cell)?;
    let caption = with_lent_vm_result(ctx, move || Ok(controller.caption()))?;
    let s = ctx.create_string(caption.as_bytes())?;
    ctx.push(s)?;
    Ok(1)
}

fn video_position(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let (controller, _) = extract_live_controller(ctx, &cell)?;
    let value = with_lent_vm_result(ctx, move || Ok(controller.position()))?;
    ctx.push(value)?;
    Ok(1)
}

fn video_state(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let (controller, _) = extract_live_controller(ctx, &cell)?;
    let value = with_lent_vm_result(ctx, move || Ok(controller.state()))?;
    ctx.push(value)?;
    Ok(1)
}

fn video_is_resource_limited(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let (controller, _) = extract_live_controller(ctx, &cell)?;
    let value = with_lent_vm_result(ctx, move || Ok(controller.is_resource_limited()))?;
    ctx.push(value)?;
    Ok(1)
}

fn video_wants_play(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let (controller, _) = extract_live_controller(ctx, &cell)?;
    let value = with_lent_vm_result(ctx, move || Ok(controller.wants_play()))?;
    ctx.push(value)?;
    Ok(1)
}

fn video_next_event(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_video(ctx)?;
    let (controller, _) = extract_live_controller(ctx, &cell)?;
    let event = with_lent_vm_result(ctx, move || Ok(controller.next_event()))?;
    match event {
        Some(text) => {
            let s = ctx.create_string(text.as_bytes())?;
            ctx.push(s)?;
        }
        None => ctx.push(vm::Value::Nil)?,
    }
    Ok(1)
}
