//! Slim non-legacy pointer/input event helpers (replaces `listener_invocation.rs`
//! when `legacy-runtime` is disabled in shipping `nux-capi` builds).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{Error, Lua, Result, Value};
use nux_runtime::{ScriptListenerActionMethod, ScriptListenerInvocation, ScriptMethod};

use super::userdata_tags::{
    self, HostFn, borrow_tagged, check_tagged_userdata, get_arg, install_methods_and_meta_tag,
    push_cached_method, push_tagged_userdata,
};

const POINTER_EVENT_METHODS_KEY: &str = "nuxie.pointer_event.methods";

struct PointerEventTagInstalled;

fn ensure_pointer_event_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<PointerEventTagInstalled>().is_some() {
        return Ok(());
    }
    install_methods_and_meta_tag(
        vm,
        userdata_tags::POINTER_EVENT,
        POINTER_EVENT_METHODS_KEY,
        &[
            ("hit", pointer_event_hit as HostFn),
            ("consume", pointer_event_hit as HostFn),
        ],
        &[
            ("__index", pointer_event_index as HostFn),
            ("__namecall", pointer_event_namecall),
        ],
    )?;
    vm.register_direct_fields::<ScriptedPointerEvent>(
        userdata_tags::POINTER_EVENT,
        &[
            ("id", |e| f64::from(e.id)),
            ("x", |e| f64::from(e.position.0)),
            ("y", |e| f64::from(e.position.1)),
            ("dx", |e| f64::from(e.delta.0)),
            ("dy", |e| f64::from(e.delta.1)),
            ("modifiers", |e| f64::from(e.modifiers)),
            ("timestamp", |e| f64::from(e.timestamp)),
        ],
    )?;
    vm.set_app_data(PointerEventTagInstalled);
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ScriptedPointerHitResult {
    #[default]
    None,
    Hit,
    HitOpaque,
}

pub(super) type ScriptedPointerHitResultHandle = Rc<Cell<ScriptedPointerHitResult>>;

struct ScriptedPointerEvent {
    id: i32,
    position: (f32, f32),
    previous_position: (f32, f32),
    delta: (f32, f32),
    modifiers: u8,
    timestamp: f32,
    hit_result: ScriptedPointerHitResultHandle,
}

pub(super) fn pointer_event_argument(
    lua: &Lua,
    id: i32,
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    modifiers: u8,
) -> Result<(crate::luau::AnyUserData, ScriptedPointerHitResultHandle)> {
    lua.with_vm(|vm| ensure_pointer_event_tag(vm).map_err(Error::from))?;
    let hit_result = Rc::new(Cell::new(ScriptedPointerHitResult::None));
    let userdata = lua.create_tagged_userdata(
        ScriptedPointerEvent {
            id,
            position: (x, y),
            previous_position: (x - dx, y - dy),
            delta: (dx, dy),
            modifiers,
            timestamp: 0.0,
            hit_result: hit_result.clone(),
        },
        userdata_tags::POINTER_EVENT,
    )?;
    Ok((userdata, hit_result))
}

fn check_pointer_event(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedPointerEvent>>, HostError> {
    check_tagged_userdata::<ScriptedPointerEvent>(
        ctx,
        1,
        userdata_tags::POINTER_EVENT,
        "PointerEvent",
    )
}

fn pointer_event_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pointer_event(ctx)?;
    let key = ctx.value(2)?;
    let Some(bytes) = userdata_tags::short_key_bytes(ctx, &key, b"previousPosition".len())? else {
        return push_cached_method(ctx, POINTER_EVENT_METHODS_KEY, key);
    };
    match bytes.as_slice() {
        b"id" => {
            let id = borrow_tagged(&cell, "PointerEvent")?.id;
            ctx.push(f64::from(id))?;
            Ok(1)
        }
        b"position" => {
            let (x, y) = borrow_tagged(&cell, "PointerEvent")?.position;
            ctx.push([x, y, 0.0_f32])?;
            Ok(1)
        }
        b"x" => {
            let x = borrow_tagged(&cell, "PointerEvent")?.position.0;
            ctx.push(f64::from(x))?;
            Ok(1)
        }
        b"y" => {
            let y = borrow_tagged(&cell, "PointerEvent")?.position.1;
            ctx.push(f64::from(y))?;
            Ok(1)
        }
        b"delta" => {
            let (dx, dy) = borrow_tagged(&cell, "PointerEvent")?.delta;
            ctx.push([dx, dy, 0.0_f32])?;
            Ok(1)
        }
        b"dx" => {
            let dx = borrow_tagged(&cell, "PointerEvent")?.delta.0;
            ctx.push(f64::from(dx))?;
            Ok(1)
        }
        b"dy" => {
            let dy = borrow_tagged(&cell, "PointerEvent")?.delta.1;
            ctx.push(f64::from(dy))?;
            Ok(1)
        }
        b"previousPosition" => {
            let (x, y) = borrow_tagged(&cell, "PointerEvent")?.previous_position;
            ctx.push([x, y, 0.0_f32])?;
            Ok(1)
        }
        b"modifiers" => {
            let mods = borrow_tagged(&cell, "PointerEvent")?.modifiers;
            ctx.push(f64::from(mods))?;
            Ok(1)
        }
        b"shift" => {
            let mods = borrow_tagged(&cell, "PointerEvent")?.modifiers;
            ctx.push((mods & 1) != 0)?;
            Ok(1)
        }
        b"ctrl" => {
            let mods = borrow_tagged(&cell, "PointerEvent")?.modifiers;
            ctx.push((mods & 2) != 0)?;
            Ok(1)
        }
        b"alt" => {
            let mods = borrow_tagged(&cell, "PointerEvent")?.modifiers;
            ctx.push((mods & 4) != 0)?;
            Ok(1)
        }
        b"meta" => {
            let mods = borrow_tagged(&cell, "PointerEvent")?.modifiers;
            ctx.push((mods & 8) != 0)?;
            Ok(1)
        }
        b"timestamp" => {
            let ts = borrow_tagged(&cell, "PointerEvent")?.timestamp;
            ctx.push(f64::from(ts))?;
            Ok(1)
        }
        _ => push_cached_method(ctx, POINTER_EVENT_METHODS_KEY, key),
    }
}

fn pointer_event_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    if method.as_slice() == b"hit" || method.as_slice() == b"consume" {
        return pointer_event_hit(ctx);
    }
    Err(HostError::new(format!(
        "attempt to call missing method '{}' of PointerEvent",
        String::from_utf8_lossy(&method)
    )))
}

fn pointer_event_hit(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pointer_event(ctx)?;
    let translucent = get_arg::<Option<bool>>(ctx, 2)?.unwrap_or(false);
    let result = if translucent {
        ScriptedPointerHitResult::Hit
    } else {
        ScriptedPointerHitResult::HitOpaque
    };
    borrow_tagged(&cell, "PointerEvent")?.hit_result.set(result);
    Ok(0)
}

fn pointer_event_new(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let id = get_arg::<i32>(ctx, 1)?;
    let position = ctx.get::<[f32; 3]>(2)?;
    let modifiers = get_arg::<Option<i32>>(ctx, 3)?.unwrap_or(0).clamp(0, 255) as u8;
    ensure_pointer_event_tag(ctx)?;
    push_tagged_userdata(
        ctx,
        ScriptedPointerEvent {
            id,
            position: (position[0], position[1]),
            previous_position: (0.0, 0.0),
            delta: (0.0, 0.0),
            timestamp: 0.0,
            modifiers,
            hit_result: Rc::new(Cell::new(ScriptedPointerHitResult::None)),
        },
        userdata_tags::POINTER_EVENT,
    )
}

pub(super) fn install_pointer_event_global(lua: &Lua) -> Result<()> {
    lua.with_vm(|vm| {
        let mut install = || -> std::result::Result<(), vm::Error> {
            let table = vm.create_table()?;
            let new_fn = userdata_tags::create_guarded_host_function(vm, "new", pointer_event_new)?;
            table.set(vm, "new", new_fn)?;
            let globals = vm.globals()?;
            globals.set(vm, "PointerEvent", table)
        };
        install().map_err(Error::from)
    })
}

pub(super) fn listener_action_argument(
    _lua: &Lua,
    _method: ScriptListenerActionMethod,
    _invocation: &ScriptListenerInvocation,
) -> Result<Value> {
    Ok(Value::Nil)
}

pub(super) fn artboard_input_invocation_vm(
    _method: ScriptMethod,
    _event: &vm::AnyUserData,
) -> Result<ScriptListenerInvocation> {
    Ok(ScriptListenerInvocation::default())
}
