//! Nuxie-owned video properties. Luau never owns a decoder or source acquisition.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{AnyUserData, Error, Lua, Result, with_lent_vm_result};

use super::userdata_tags::{
    self, HostFn, borrow_tagged, check_tagged_userdata, dispatch_namecall, get_arg,
    install_method_table_tag,
};

const VIDEO_METHODS: &[(&str, HostFn)] = &[
    ("duration", video_duration),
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
];

struct VideoControllerTagInstalled;

fn ensure_video_controller_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<VideoControllerTagInstalled>().is_some() {
        return Ok(());
    }
    install_method_table_tag(
        vm,
        userdata_tags::VIDEO_CONTROLLER,
        VIDEO_METHODS,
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

#[inline(never)]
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

#[inline(never)]
fn video_op(ctx: &mut HostCtx<'_>, op: u8) -> std::result::Result<usize, HostError> {
    enum VideoOut {
        Mutated,
        Num(f64),
        Bool(bool),
        Str(String),
        OptStr(Option<&'static str>),
    }

    let cell = check_video(ctx)?;
    let (a0, a1, b0) = match op {
        3 => (get_arg::<f64>(ctx, 2)?, 0.0, false),
        4 | 5 => (f64::from(get_arg::<f32>(ctx, 2)?), 0.0, false),
        6 | 7 => (0.0, 0.0, get_arg::<bool>(ctx, 2)?),
        8 => (get_arg::<f64>(ctx, 2)?, get_arg::<f64>(ctx, 3)?, false),
        _ => (0.0, 0.0, false),
    };
    let (controller, needs_update) = extract_live_controller(ctx, &cell)?;
    if op == 9 {
        let image = super::lua_image::create_scripted_image_vm(
            ctx,
            super::lua_image::ScriptedImage::from_video_controller(controller),
        )?;
        return userdata_tags::push_val(ctx, vm::Value::UserData(image));
    }
    let out = with_lent_vm_result(ctx, move || {
        Ok(match op {
            0 => VideoOut::Num(controller.duration()),
            1 => {
                controller.play();
                VideoOut::Mutated
            }
            2 => {
                controller.pause();
                VideoOut::Mutated
            }
            3 => {
                controller.seek(a0);
                VideoOut::Mutated
            }
            4 => {
                controller.set_rate(a0 as f32);
                VideoOut::Mutated
            }
            5 => {
                controller.set_volume(a0 as f32);
                VideoOut::Mutated
            }
            6 => {
                controller.set_muted(b0);
                VideoOut::Mutated
            }
            7 => {
                controller.set_looping(b0);
                VideoOut::Mutated
            }
            8 => {
                controller.set_loop_range(a0, a1);
                VideoOut::Mutated
            }
            10 => VideoOut::Str(controller.caption()),
            11 => VideoOut::Num(controller.position()),
            12 => VideoOut::Num(f64::from(controller.state())),
            13 => VideoOut::Bool(controller.is_resource_limited()),
            14 => VideoOut::Bool(controller.wants_play()),
            _ => VideoOut::OptStr(controller.next_event()),
        })
    })?;
    let val = match out {
        VideoOut::Mutated => {
            needs_update.set(true);
            return Ok(0);
        }
        VideoOut::Num(n) => vm::Value::Number(n),
        VideoOut::Bool(b) => vm::Value::Boolean(b),
        VideoOut::Str(s) => vm::Value::String(ctx.create_string(s.as_bytes())?),
        VideoOut::OptStr(Some(s)) => vm::Value::String(ctx.create_string(s.as_bytes())?),
        VideoOut::OptStr(None) => vm::Value::Nil,
    };
    userdata_tags::push_val(ctx, val)
}

fn video_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    dispatch_namecall(ctx, "VideoController", VIDEO_METHODS)
}

fn video_duration(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 0)
}
fn video_play(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 1)
}
fn video_pause(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 2)
}
fn video_seek(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 3)
}
fn video_set_rate(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 4)
}
fn video_set_volume(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 5)
}
fn video_set_muted(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 6)
}
fn video_set_looping(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 7)
}
fn video_set_loop_range(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 8)
}
fn video_image(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 9)
}
fn video_caption(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 10)
}
fn video_position(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 11)
}
fn video_state(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 12)
}
fn video_is_resource_limited(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 13)
}
fn video_wants_play(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 14)
}
fn video_next_event(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    video_op(ctx, 15)
}
