//! Scroll input binding from `src/lua/math/lua_input.cpp` and `rive_lua_libs.hpp`.
use super::listener_invocation::{ScriptedPointerHitResult, ScriptedPointerHitResultHandle};
use crate::luau::{
    AnyUserData, Error, Lua, MultiValue, Result, Table, UserData, UserDataMethods, Value, Vector,
};
use nuxie_runtime::source::{
    math::vec2d::Vec2D,
    scroll_event::{ScrollEvent, ScrollPhase},
};
use std::{cell::Cell, rc::Rc};

pub(super) struct ScriptedScrollEvent {
    pub id: i32,
    pub position: Vec2D,
    pub event: ScrollEvent,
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
) -> Result<(AnyUserData, ScriptedPointerHitResultHandle)> {
    let hit_result = Rc::new(Cell::new(ScriptedPointerHitResult::None));
    let userdata = lua.create_userdata(ScriptedScrollEvent {
        id,
        position: Vec2D::new(x, y),
        event,
        timestamp,
        hit_result: hit_result.clone(),
    })?;
    prepare_metatable(lua, userdata.clone())?;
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

fn prepare_metatable(lua: &Lua, userdata: AnyUserData) -> Result<()> {
    let metatable: Table = lua.getmetatable(userdata)?;
    if !metatable.is_readonly() {
        metatable.set(
            "__index",
            lua.create_function(|lua, (userdata, key): (AnyUserData, Value)| {
                let key: crate::luau::LuaString = lua.unpack(key)?;
                let event = userdata.borrow::<ScriptedScrollEvent>()?;
                match key.to_string_lossy().as_str() {
                    "id" => lua.pack(event.id),
                    "position" => lua.pack(Vector::new(event.position.x, event.position.y, 0.0)),
                    "delta" => lua.pack(Vector::new(event.event.delta.x, event.event.delta.y, 0.0)),
                    "phase" => lua.pack(phase_name(event.event.phase)),
                    "precise" => lua.pack(event.event.precise),
                    "timeStamp" => lua.pack(event.timestamp),
                    _ => Err(Error::runtime(format!(
                        "{} is not a valid field of ScrollEvent",
                        key.to_string_lossy()
                    ))),
                }
            })?,
        )?;
        metatable.set_readonly(true);
    }
    Ok(())
}

impl UserData for ScriptedScrollEvent {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method("__namecall", |lua, this, _: MultiValue| {
            // Seam rows R21 to R23: the running namecall method.
            let name = lua
                .namecall_method()
                .map(|m| String::from_utf8_lossy(&m).into_owned())
                .unwrap_or_default();
            if name == "hit" {
                this.hit_result.set(ScriptedPointerHitResult::HitOpaque);
                Ok(())
            } else {
                Err(Error::runtime(format!(
                    "{name} is not a valid method of ScrollEvent"
                )))
            }
        });
    }
}
