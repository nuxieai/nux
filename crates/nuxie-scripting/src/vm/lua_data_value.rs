//! `DataValue` userdata and constructors corresponding to
//! `src/lua/lua_data_value.cpp`.

use crate::luau::{
    AnyUserData, Error, Function, Lua, LuaString, Result, UserData, UserDataFields,
    UserDataMethods, Value,
};
use nuxie_runtime::{ScriptCoreString, ScriptValue};

use super::host_memory_budget::HostMemoryCharge;
use super::script_value_to_lua;

const DATA_VALUE_METATABLE_PATCHER: &str = "rive_data_value_metatable_patcher";

#[cfg(test)]
mod upstream_checked_data_value_tests {
    use super::*;
    use crate::vm::{
        ScriptVm,
        lua_path::{ScriptedPath, create_scripted_path},
    };

    #[test]
    fn lua_todatavalue_accepts_the_four_data_value_kinds_only() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let lua = vm.lua();
        for expected in [
            ScriptValue::Number(3.0),
            ScriptValue::String("hi".into()),
            ScriptValue::Bool(true),
            ScriptValue::Color(0xFF00FF00),
        ] {
            let value = Value::UserData(create_data_value(lua, expected.clone()).unwrap());
            let accepted = lua_todatavalue(&value)
                .unwrap()
                .expect("DataValue accepted");
            assert_eq!(accepted, expected);
        }
        assert!(lua_todatavalue(&Value::Nil).unwrap().is_none());
        assert!(lua_todatavalue(&Value::Number(42.0)).unwrap().is_none());
        let mut source = nuxie_render_api::RawPath::new();
        source.move_to(0.0, 0.0);
        let path_data = Value::UserData(
            create_scripted_path(lua, ScriptedPath::from_render_raw_path(source)).unwrap(),
        );
        assert!(matches!(&path_data, Value::UserData(_)));
        assert!(lua_todatavalue(&path_data).unwrap().is_none());
    }
}

#[derive(Debug)]
pub(super) struct ScriptedDataValue {
    value: ScriptValue,
    /// The bytes of a string value, which live outside the VM.
    charge: HostMemoryCharge,
}

/// Host bytes a value holds outside the VM: the buffer of a string.
fn host_bytes(value: &ScriptValue) -> usize {
    match value {
        ScriptValue::String(value) => value.capacity(),
        ScriptValue::CoreString(value) => value.as_bytes().len(),
        _ => 0,
    }
}

/// Checked counterpart of lua_todatavalue. The approved Rust wrapper unifies
/// the four concrete C++ userdata classes, so check both its type and value kind.
pub(super) fn lua_todatavalue(value: &Value) -> Result<Option<ScriptValue>> {
    let Value::UserData(value) = value else {
        return Ok(None);
    };
    if !value.is::<ScriptedDataValue>() {
        return Ok(None);
    }
    let value = value.borrow::<ScriptedDataValue>()?;
    Ok(match value.value() {
        ScriptValue::Number(_)
        | ScriptValue::String(_)
        | ScriptValue::CoreString(_)
        | ScriptValue::Bool(_)
        | ScriptValue::Color(_) => Some(value.value().clone()),
        _ => None,
    })
}

impl ScriptedDataValue {
    /// A value charged to the VM's budget for the string it holds.
    pub(super) fn new(lua: &Lua, value: ScriptValue) -> Result<Self> {
        let charge = HostMemoryCharge::for_lua(lua, host_bytes(&value))?;
        Ok(Self { value, charge })
    }

    pub(super) fn value(&self) -> &ScriptValue {
        &self.value
    }

    fn color_channel(&self, name: &str, shift: u32) -> Result<u32> {
        let ScriptValue::Color(value) = self.value else {
            return Err(Error::runtime(format!(
                "'{name}' is not a valid index of DataValue"
            )));
        };
        Ok((value >> shift) & 0xff)
    }

    fn set_color_channel(&mut self, shift: u32, channel: i32) {
        if let ScriptValue::Color(value) = &mut self.value {
            let mask = !(0xff_u32 << shift);
            *value = (*value & mask) | (((channel as u32) & 0xff) << shift);
        }
    }
}

pub(super) fn checked_number(lua: &Lua, value: Value) -> Result<f64> {
    lua.coerce_number(value)?
        .ok_or_else(|| Error::runtime("expected number"))
}

fn checked_integer(lua: &Lua, value: Value) -> Result<i32> {
    checked_number(lua, value).map(|value| value as i32)
}

/// The string a data value keeps once `charge` is checked to have room for
/// all of it: the copy is made only then.
fn charged_string(lua: &Lua, charge: &mut HostMemoryCharge, value: Value) -> Result<Vec<u8>> {
    let value: LuaString = lua.unpack(value)?;
    charge.attach(lua)?;
    charge.check_fits(value.len())?;
    Ok(string_prefix(&value))
}

/// The bytes before the first NUL.
fn string_prefix(value: &LuaString) -> Vec<u8> {
    let mut bytes = value.as_bytes();
    if let Some(nul) = bytes.iter().position(|byte| *byte == 0) {
        // The value is kept, and charged by its capacity: drop the rest.
        bytes.truncate(nul);
        bytes.shrink_to_fit();
    }
    bytes
}

/// Sets a value, charging a new string before it replaces the old one.
fn set_value(
    lua: &Lua,
    current: &mut ScriptValue,
    charge: &mut HostMemoryCharge,
    value: Value,
) -> Result<()> {
    let next = match current {
        ScriptValue::Number(_) => ScriptValue::Number(checked_number(lua, value)? as f32 as f64),
        ScriptValue::String(_) => match String::from_utf8(charged_string(lua, charge, value)?) {
            Ok(value) => ScriptValue::String(value),
            Err(error) => ScriptValue::CoreString(ScriptCoreString::from_bytes(error.into_bytes())),
        },
        ScriptValue::CoreString(_) => ScriptValue::CoreString(ScriptCoreString::from_bytes(
            charged_string(lua, charge, value)?,
        )),
        ScriptValue::Bool(_) => match value {
            Value::Boolean(value) => ScriptValue::Bool(value),
            value => {
                return Err(Error::runtime(format!(
                    "expected boolean, got {}",
                    value.type_name()
                )));
            }
        },
        ScriptValue::Color(_) => ScriptValue::Color(super::lua_color::required_unsigned(
            lua,
            Some(&value),
            "color",
        )?),
        expected => {
            return Err(Error::runtime(format!(
                "cannot assign Lua {} to scripted data value {expected:?}",
                value.type_name()
            )));
        }
    };
    charge.attach(lua)?;
    charge.set(host_bytes(&next))?;
    *current = next;
    Ok(())
}

impl UserData for ScriptedDataValue {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("value", |lua, this| {
            Ok(script_value_to_lua(lua, &this.value))
        });
        fields.add_field_method_set("value", |lua, this, value: Value| {
            set_value(lua, &mut this.value, &mut this.charge, value)
        });
        for (name, shift) in [("red", 16), ("green", 8), ("blue", 0), ("alpha", 24)] {
            fields.add_field_method_get(name, move |_, this| this.color_channel(name, shift));
            fields.add_field_method_set(name, move |lua, this, value: Value| {
                if !matches!(this.value, ScriptValue::Color(_)) {
                    return Ok(());
                }
                this.set_color_channel(shift, checked_integer(lua, value)?);
                Ok(())
            });
        }
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("isNumber", |_, this, ()| {
            Ok(matches!(this.value, ScriptValue::Number(_)))
        });
        methods.add_method("isString", |_, this, ()| {
            Ok(matches!(
                this.value,
                ScriptValue::String(_) | ScriptValue::CoreString(_)
            ))
        });
        methods.add_method("isBoolean", |_, this, ()| {
            Ok(matches!(this.value, ScriptValue::Bool(_)))
        });
        methods.add_method("isColor", |_, this, ()| {
            Ok(matches!(this.value, ScriptValue::Color(_)))
        });
    }
}

pub(super) fn create_data_value(lua: &Lua, value: ScriptValue) -> Result<AnyUserData> {
    let userdata = lua.create_userdata(ScriptedDataValue::new(lua, value)?)?;
    let patcher = ensure_metatable_patcher(lua)?;
    patcher.call(userdata)
}

/// Data values are also created on states that never ran the full VM boot
/// (e.g. a bare `LuaScriptInstance`), so the patcher installs on first use.
fn ensure_metatable_patcher(lua: &Lua) -> Result<Function> {
    if let Some(patcher) =
        lua.named_registry_value::<Option<Function>>(DATA_VALUE_METATABLE_PATCHER)?
    {
        return Ok(patcher);
    }
    let patcher: Function = super::embedded_chunk::EmbeddedChunk::DataValueMetatable.run(lua)?;
    lua.set_named_registry_value(DATA_VALUE_METATABLE_PATCHER, &patcher)?;
    Ok(patcher)
}

#[cfg(all(test, feature = "compiler"))]
pub(super) const DATA_VALUE_METATABLE_PATCHER_SOURCE: &str = r#"
local getmetatable = getmetatable
return function(value)
    local metatable = getmetatable(value)
    if metatable.__riveDataValuePatched then
        return value
    end
    local index = metatable.__index
    local newindex = metatable.__newindex
    metatable.__index = function(self, key)
        local result = index(self, key)
        if result ~= nil then
            return result
        end
        error(`'{tostring(key)}' is not a valid index of DataValue`, 2)
    end
    metatable.__newindex = function(self, key, newValue)
        if key == "value" or key == "red" or key == "green"
            or key == "blue" or key == "alpha" then
            return newindex(self, key, newValue)
        end
    end
    metatable.__riveDataValuePatched = true
    return value
end
"#;

pub(super) fn install_data_value_global(lua: &Lua) -> Result<()> {
    ensure_metatable_patcher(lua)?;

    let data_value = lua.create_table();
    data_value.set(
        "number",
        lua.create_function(|lua, ()| create_data_value(lua, ScriptValue::Number(0.0)))?,
    )?;
    data_value.set(
        "string",
        lua.create_function(|lua, ()| create_data_value(lua, ScriptValue::String(String::new())))?,
    )?;
    data_value.set(
        "boolean",
        lua.create_function(|lua, ()| create_data_value(lua, ScriptValue::Bool(false)))?,
    )?;
    data_value.set(
        "color",
        lua.create_function(|lua, ()| create_data_value(lua, ScriptValue::Color(0)))?,
    )?;
    data_value.set_readonly(true);
    lua.globals().set("DataValue", data_value)
}
