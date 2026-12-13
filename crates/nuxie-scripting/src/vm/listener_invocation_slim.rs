//! Slim non-legacy pointer/input event helpers (replaces `listener_invocation.rs`
//! when `legacy-runtime` is disabled in shipping `nux-capi` builds).

use std::cell::Cell;
use std::rc::Rc;

use crate::luau::{
    AnyUserData, Lua, Result, UserData, UserDataFields, UserDataMethods, Value, Vector as LuaVector,
};
use nuxie_runtime::{ScriptListenerActionMethod, ScriptListenerInvocation, ScriptMethod};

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
    timestamp: f32,
    hit_result: ScriptedPointerHitResultHandle,
}

impl UserData for ScriptedPointerEvent {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("id", |_, this| Ok(this.id));
        fields.add_field_method_get("position", |_, this| {
            Ok(LuaVector::new(this.position.0, this.position.1, 0.0))
        });
        fields.add_field_method_get("previousPosition", |_, this| {
            Ok(LuaVector::new(
                this.previous_position.0,
                this.previous_position.1,
                0.0,
            ))
        });
        fields.add_field_method_get("timestamp", |_, this| Ok(this.timestamp));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("hit", |_, this, translucent: Option<bool>| {
            let result = if translucent.unwrap_or(false) {
                ScriptedPointerHitResult::Hit
            } else {
                ScriptedPointerHitResult::HitOpaque
            };
            this.hit_result.set(result);
            Ok(())
        });
    }
}

pub(super) fn install_pointer_event_global(lua: &Lua) -> Result<()> {
    let table = lua.create_table();
    let new_fn = lua.create_function(|lua, (id, position): (i32, LuaVector)| {
        lua.create_userdata(ScriptedPointerEvent {
            id,
            position: (position.x(), position.y()),
            previous_position: (0.0, 0.0),
            timestamp: 0.0,
            hit_result: Rc::new(Cell::new(ScriptedPointerHitResult::None)),
        })
    })?;
    table.set("new", new_fn)?;
    lua.globals().set("PointerEvent", table)?;
    Ok(())
}

pub(super) fn listener_action_argument(
    _lua: &Lua,
    _method: ScriptListenerActionMethod,
    _invocation: &ScriptListenerInvocation,
) -> Result<Value> {
    Ok(Value::Nil)
}

pub(super) fn artboard_input_invocation(
    _method: ScriptMethod,
    _event: &AnyUserData,
) -> Result<ScriptListenerInvocation> {
    Ok(ScriptListenerInvocation::default())
}
