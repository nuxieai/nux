//! Scroll input binding from `src/lua/math/lua_input.cpp` and `rive_lua_libs.hpp`.
use std::cell::Cell;
use std::rc::Rc;

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{AnyUserData, Error, Lua, Result};
use nux_runtime::source::{
    math::vec2d::Vec2D,
    scroll_event::{ScrollEvent, ScrollPhase},
};

use super::listener_invocation::{ScriptedPointerHitResult, ScriptedPointerHitResultHandle};
use super::userdata_tags::{self, HostFn, borrow_tagged, check_tagged_userdata};

struct ScrollEventTagInstalled;

fn ensure_scroll_event_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<ScrollEventTagInstalled>().is_some() {
        return Ok(());
    }
    let metatable = vm.create_table()?;
    for (name, function) in [
        ("__index", scroll_event_index as HostFn),
        ("__namecall", scroll_event_namecall),
    ] {
        let f = userdata_tags::create_guarded_host_function(vm, name, function)?;
        metatable.set(vm, name, f)?;
    }
    metatable.set_readonly(vm, true)?;
    userdata_tags::install_builtin_tag_metatable(vm, userdata_tags::SCROLL_EVENT, &metatable)?;
    vm.register_direct_fields::<ScriptedScrollEvent>(
        userdata_tags::SCROLL_EVENT,
        &[
            ("id", |e| f64::from(e.id)),
            ("x", |e| f64::from(e.position.x)),
            ("y", |e| f64::from(e.position.y)),
            ("dx", |e| f64::from(e.event.delta.x)),
            ("dy", |e| f64::from(e.event.delta.y)),
            ("modifiers", |e| f64::from(e.modifiers)),
            ("timeStamp", |e| f64::from(e.timestamp)),
        ],
    )?;
    vm.set_app_data(ScrollEventTagInstalled);
    Ok(())
}

pub(super) struct ScriptedScrollEvent {
    pub id: i32,
    pub position: Vec2D,
    pub event: ScrollEvent,
    pub modifiers: u8,
    pub timestamp: f32,
    hit_result: ScriptedPointerHitResultHandle,
}

pub(super) fn scroll_event_argument(
    lua: &Lua,
    id: i32,
    x: f32,
    y: f32,
    event: ScrollEvent,
    timestamp: f32,
    modifiers: u8,
) -> Result<(AnyUserData, ScriptedPointerHitResultHandle)> {
    lua.with_vm(|vm| ensure_scroll_event_tag(vm).map_err(Error::from))?;
    let hit_result = Rc::new(Cell::new(ScriptedPointerHitResult::None));
    let userdata = lua.create_tagged_userdata(
        ScriptedScrollEvent {
            id,
            position: Vec2D::new(x, y),
            event,
            modifiers,
            timestamp,
            hit_result: hit_result.clone(),
        },
        userdata_tags::SCROLL_EVENT,
    )?;
    Ok((userdata, hit_result))
}

fn phase_name(phase: ScrollPhase) -> &'static str {
    match phase {
        ScrollPhase::Begin => "begin",
        ScrollPhase::Update => "update",
        ScrollPhase::End => "end",
        ScrollPhase::Momentum => "momentum",
        ScrollPhase::InertiaCancel => "inertiaCancel",
    }
}

fn scroll_event_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_tagged_userdata::<ScriptedScrollEvent>(
        ctx,
        1,
        userdata_tags::SCROLL_EVENT,
        "ScrollEvent",
    )?;
    let key = ctx.value(2)?;
    if matches!(key, vm::Value::String(_)) && ctx.objlen(&key)? > b"timeStamp".len() {
        return Err(Error::runtime("key is not a valid field of ScrollEvent").into_host());
    }
    let bytes = userdata_tags::from_vm_arg::<Vec<u8>>(ctx, key)?;
    let event = borrow_tagged(&cell, "ScrollEvent")?;
    match bytes.as_slice() {
        b"id" => {
            let id = event.id;
            drop(event);
            ctx.push(f64::from(id))?;
            Ok(1)
        }
        b"position" => {
            let pos = [event.position.x, event.position.y, 0.0_f32];
            drop(event);
            ctx.push(pos)?;
            Ok(1)
        }
        b"x" => {
            let x = event.position.x;
            drop(event);
            ctx.push(f64::from(x))?;
            Ok(1)
        }
        b"y" => {
            let y = event.position.y;
            drop(event);
            ctx.push(f64::from(y))?;
            Ok(1)
        }
        b"delta" => {
            let delta = [event.event.delta.x, event.event.delta.y, 0.0_f32];
            drop(event);
            ctx.push(delta)?;
            Ok(1)
        }
        b"dx" => {
            let dx = event.event.delta.x;
            drop(event);
            ctx.push(f64::from(dx))?;
            Ok(1)
        }
        b"dy" => {
            let dy = event.event.delta.y;
            drop(event);
            ctx.push(f64::from(dy))?;
            Ok(1)
        }
        b"phase" => {
            let phase = phase_name(event.event.phase);
            drop(event);
            ctx.push(phase)?;
            Ok(1)
        }
        b"precise" => {
            let precise = event.event.precise;
            drop(event);
            ctx.push(precise)?;
            Ok(1)
        }
        b"timeStamp" => {
            let ts = event.timestamp;
            drop(event);
            ctx.push(f64::from(ts))?;
            Ok(1)
        }
        b"modifiers" => {
            let mods = event.modifiers;
            drop(event);
            ctx.push(f64::from(mods))?;
            Ok(1)
        }
        b"shift" => {
            let mods = event.modifiers;
            drop(event);
            ctx.push((mods & 1) != 0)?;
            Ok(1)
        }
        b"ctrl" => {
            let mods = event.modifiers;
            drop(event);
            ctx.push((mods & 2) != 0)?;
            Ok(1)
        }
        b"alt" => {
            let mods = event.modifiers;
            drop(event);
            ctx.push((mods & 4) != 0)?;
            Ok(1)
        }
        b"meta" => {
            let mods = event.modifiers;
            drop(event);
            ctx.push((mods & 8) != 0)?;
            Ok(1)
        }
        _ => {
            drop(event);
            Err(Error::runtime(format!(
                "{} is not a valid field of ScrollEvent",
                String::from_utf8_lossy(&bytes)
            ))
            .into_host())
        }
    }
}

fn scroll_event_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_tagged_userdata::<ScriptedScrollEvent>(
        ctx,
        1,
        userdata_tags::SCROLL_EVENT,
        "ScrollEvent",
    )?;
    let method = ctx.namecall_method().unwrap_or_default();
    if method.as_slice() == b"hit" || method.as_slice() == b"consume" {
        borrow_tagged(&cell, "ScrollEvent")?
            .hit_result
            .set(ScriptedPointerHitResult::HitOpaque);
        Ok(0)
    } else {
        Err(Error::runtime(format!(
            "{} is not a valid method of ScrollEvent",
            String::from_utf8_lossy(&method)
        ))
        .into_host())
    }
}

pub(super) use super::listener_invocation::pointer_event_argument;

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::*;
    use crate::vm::ScriptVm;

    #[test]
    fn scroll_event_rejects_short_and_long_unknown_fields() {
        let vm = ScriptVm::new();
        let (ev, _) =
            scroll_event_argument(vm.lua(), 1, 10.0, 20.0, ScrollEvent::default(), 0.5, 0).unwrap();
        vm.lua().globals().set("ev", ev).unwrap();
        let (ts, short_ok, long_ok, long_err): (f32, bool, bool, String) = vm
            .lua()
            .load(
                r#"
                local short_ok = pcall(function() return ev.missing end)
                local long_ok, long_err = pcall(function() return ev.veryLongUnknownFieldName end)
                return ev.timeStamp, short_ok, long_ok, tostring(long_err)
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(ts, 0.5);
        assert!(!short_ok);
        assert!(
            !long_ok,
            "long unknown ScrollEvent field must error, not return nil"
        );
        assert!(
            long_err.contains("not a valid field of ScrollEvent"),
            "unexpected error: {long_err}"
        );
    }
}
