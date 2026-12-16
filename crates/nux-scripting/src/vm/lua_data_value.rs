//! `DataValue` userdata and constructors corresponding to
//! `src/lua/lua_data_value.cpp`.

use std::cell::RefCell;
use std::rc::Rc;

use crate::luau::vm::{self, HostCtx, HostError};
#[cfg(test)]
use crate::luau::{AnyUserData, Value};
use crate::luau::{Error, Lua, Result};
use nux_runtime::{ScriptCoreString, ScriptValue};

use super::host_memory_budget::HostMemoryCharge;
use super::userdata_tags::{
    self, HostFn, borrow_tagged, borrow_tagged_mut, check_tagged_userdata,
    install_methods_and_meta_tag, push_cached_method, push_tagged_userdata,
};

const DATA_VALUE_METHODS_KEY: &str = "nuxie.data_value.methods";

struct DataValueTagInstalled;

fn ensure_data_value_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<DataValueTagInstalled>().is_some() {
        return Ok(());
    }
    install_methods_and_meta_tag(
        vm,
        userdata_tags::DATA_VALUE,
        DATA_VALUE_METHODS_KEY,
        &[
            ("isNumber", data_value_is_number as HostFn),
            ("isString", data_value_is_string),
            ("isBoolean", data_value_is_boolean),
            ("isColor", data_value_is_color),
        ],
        &[
            ("__index", data_value_index as HostFn),
            ("__newindex", data_value_newindex),
            ("__namecall", data_value_namecall),
        ],
    )?;
    vm.set_app_data(DataValueTagInstalled);
    Ok(())
}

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
        let mut source = nux_render_api::RawPath::new();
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

/// Direct safe-VM counterpart of [`lua_todatavalue`].
pub(super) fn lua_todatavalue_vm(vm: &vm::Vm, value: &vm::Value) -> Result<Option<ScriptValue>> {
    let vm::Value::UserData(ud) = value else {
        return Ok(None);
    };
    let Ok(cell) = ud.cell::<ScriptedDataValue>(vm) else {
        return Ok(None);
    };
    let value = crate::SafeRefCell::safe_borrow(&cell)?;
    Ok(match value.value() {
        ScriptValue::Number(_)
        | ScriptValue::String(_)
        | ScriptValue::CoreString(_)
        | ScriptValue::Bool(_)
        | ScriptValue::Color(_) => Some(value.value().clone()),
        _ => None,
    })
}

/// Checked counterpart of lua_todatavalue. The approved Rust wrapper unifies
/// the four concrete C++ userdata classes, so check both its type and value kind.
#[cfg(test)]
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
    #[cfg(test)]
    pub(super) fn new(lua: &Lua, value: ScriptValue) -> Result<Self> {
        let charge = HostMemoryCharge::for_lua(lua, host_bytes(&value))?;
        Ok(Self { value, charge })
    }

    fn new_vm(vm: &mut vm::Vm, value: ScriptValue) -> std::result::Result<Self, HostError> {
        let charge = HostMemoryCharge::for_vm(vm, host_bytes(&value)).map_err(Error::into_host)?;
        Ok(Self { value, charge })
    }

    pub(super) fn value(&self) -> &ScriptValue {
        &self.value
    }

    fn color_channel(&self, name: &str, shift: u32) -> std::result::Result<u32, HostError> {
        let ScriptValue::Color(value) = self.value else {
            return Err(HostError::new(format!(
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

fn checked_number_vm(vm: &mut vm::Vm, value: &vm::Value) -> std::result::Result<f64, HostError> {
    if let vm::Value::Number(number) = *value {
        return Ok(if number == 0.0 { 0.0 } else { number });
    }
    vm.coerce_number(value)?
        .ok_or_else(|| Error::runtime("expected number").into_host())
}

fn checked_integer_vm(vm: &mut vm::Vm, value: &vm::Value) -> std::result::Result<i32, HostError> {
    checked_number_vm(vm, value).map(|value| value as i32)
}

/// The string a data value keeps once `charge` is checked to have room for
/// all of it: the copy is made only then.
fn charged_string_vm(
    vm: &mut vm::Vm,
    charge: &mut HostMemoryCharge,
    value: vm::Value,
) -> std::result::Result<Vec<u8>, HostError> {
    let value = match value {
        vm::Value::Integer(integer) => {
            let bytes = integer
                .to_string()
                .into_bytes()
                .into_boxed_slice()
                .into_vec();
            charge.attach_vm(vm).map_err(Error::into_host)?;
            charge.check_fits(bytes.len()).map_err(Error::into_host)?;
            return Ok(bytes);
        }
        vm::Value::Number(number) => {
            let bytes = userdata_tags::format_number_for_string(number)
                .into_bytes()
                .into_boxed_slice()
                .into_vec();
            charge.attach_vm(vm).map_err(Error::into_host)?;
            charge.check_fits(bytes.len()).map_err(Error::into_host)?;
            return Ok(bytes);
        }
        vm::Value::String(value) => value,
        other => {
            return Err(Error::FromLuaConversionError {
                from: other.type_name(),
                to: "String".to_owned(),
                message: None,
            }
            .into_host());
        }
    };
    let len = vm.objlen(&vm::Value::String(value.clone()))?;
    charge.attach_vm(vm).map_err(Error::into_host)?;
    charge.check_fits(len).map_err(Error::into_host)?;
    let mut bytes = value.as_bytes(vm)?;
    if let Some(nul) = bytes.iter().position(|byte| *byte == 0) {
        // The value is kept, and charged by its capacity: drop the rest.
        bytes.truncate(nul);
        bytes.shrink_to_fit();
    }
    Ok(bytes)
}

/// Sets a value, charging a new string before it replaces the old one.
fn set_value_vm(
    vm: &mut vm::Vm,
    current: &mut ScriptValue,
    charge: &mut HostMemoryCharge,
    value: vm::Value,
) -> std::result::Result<(), HostError> {
    let next = match current {
        ScriptValue::Number(_) => ScriptValue::Number(checked_number_vm(vm, &value)? as f32 as f64),
        ScriptValue::String(_) => match String::from_utf8(charged_string_vm(vm, charge, value)?) {
            Ok(value) => ScriptValue::String(value),
            Err(error) => ScriptValue::CoreString(ScriptCoreString::from_bytes(error.into_bytes())),
        },
        ScriptValue::CoreString(_) => ScriptValue::CoreString(ScriptCoreString::from_bytes(
            charged_string_vm(vm, charge, value)?,
        )),
        ScriptValue::Bool(_) => match value {
            vm::Value::Boolean(value) => ScriptValue::Bool(value),
            value => {
                return Err(
                    Error::runtime(format!("expected boolean, got {}", value.type_name()))
                        .into_host(),
                );
            }
        },
        ScriptValue::Color(_) => ScriptValue::Color(super::lua_color::required_unsigned_vm(
            vm,
            Some(&value),
            "color",
        )?),
        expected => {
            return Err(Error::runtime(format!(
                "cannot assign Lua {} to scripted data value {expected:?}",
                value.type_name()
            ))
            .into_host());
        }
    };
    charge.attach_vm(vm).map_err(Error::into_host)?;
    charge.set(host_bytes(&next)).map_err(Error::into_host)?;
    *current = next;
    Ok(())
}

fn script_value_to_vm(
    vm: &mut vm::Vm,
    value: &ScriptValue,
) -> std::result::Result<vm::Value, HostError> {
    Ok(match value {
        ScriptValue::Nil => vm::Value::Nil,
        ScriptValue::Bool(value) => vm::Value::Boolean(*value),
        ScriptValue::Number(value) => vm::Value::Number(*value),
        ScriptValue::String(value) => vm::Value::String(vm.create_string(value.as_bytes())?),
        ScriptValue::CoreString(value) => {
            vm::Value::String(vm.create_string(value.as_c_str_bytes())?)
        }
        ScriptValue::Color(value) => vm::Value::Number(f64::from(*value)),
        ScriptValue::Vec2 { x, y } => vm::Value::Vector([*x, *y, 0.0]),
        ScriptValue::Vec3 { x, y, z } => vm::Value::Vector([*x, *y, *z]),
    })
}

fn check_data_value(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedDataValue>>, HostError> {
    check_tagged_userdata::<ScriptedDataValue>(ctx, 1, userdata_tags::DATA_VALUE, "DataValue")
}

fn data_value_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_data_value(ctx)?;
    let key = ctx.value(2)?;
    if let Some(bytes) = userdata_tags::short_key_bytes(ctx, &key, b"isBoolean".len())? {
        match bytes.as_slice() {
            b"value" => {
                let vm_val = {
                    let this = borrow_tagged(&cell, "DataValue")?;
                    script_value_to_vm(ctx, &this.value)?
                };
                if matches!(vm_val, vm::Value::Nil) {
                    return Err(HostError::new("'value' is not a valid index of DataValue"));
                }
                ctx.push(vm_val)?;
                return Ok(1);
            }
            b"red" => {
                let ch = borrow_tagged(&cell, "DataValue")?.color_channel("red", 16)?;
                ctx.push(f64::from(ch))?;
                return Ok(1);
            }
            b"green" => {
                let ch = borrow_tagged(&cell, "DataValue")?.color_channel("green", 8)?;
                ctx.push(f64::from(ch))?;
                return Ok(1);
            }
            b"blue" => {
                let ch = borrow_tagged(&cell, "DataValue")?.color_channel("blue", 0)?;
                ctx.push(f64::from(ch))?;
                return Ok(1);
            }
            b"alpha" => {
                let ch = borrow_tagged(&cell, "DataValue")?.color_channel("alpha", 24)?;
                ctx.push(f64::from(ch))?;
                return Ok(1);
            }
            b"isNumber" | b"isString" | b"isBoolean" | b"isColor" => {
                return push_cached_method(ctx, DATA_VALUE_METHODS_KEY, key);
            }
            _ => {}
        }
    }
    Err(ctx.tostring_value_error(2, "'", "' is not a valid index of DataValue"))
}

fn data_value_newindex(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_data_value(ctx)?;
    let key = ctx.value(2)?;
    let Some(bytes) = userdata_tags::short_key_bytes(ctx, &key, b"value".len())? else {
        // Unknown field writes silently no-op, matching pinned lua_data_value.cpp.
        return Ok(0);
    };
    let value = ctx.value(3)?;
    match bytes.as_slice() {
        b"value" => {
            let mut this = borrow_tagged_mut(&cell, "DataValue")?;
            let ScriptedDataValue {
                value: current,
                charge,
            } = &mut *this;
            set_value_vm(ctx, current, charge, value)?;
        }
        b"red" => set_color_channel_field(ctx, &cell, 16, &value)?,
        b"green" => set_color_channel_field(ctx, &cell, 8, &value)?,
        b"blue" => set_color_channel_field(ctx, &cell, 0, &value)?,
        b"alpha" => set_color_channel_field(ctx, &cell, 24, &value)?,
        // Unknown field writes silently no-op.
        _ => {}
    }
    Ok(0)
}

fn set_color_channel_field(
    ctx: &mut HostCtx<'_>,
    cell: &Rc<RefCell<ScriptedDataValue>>,
    shift: u32,
    value: &vm::Value,
) -> std::result::Result<(), HostError> {
    if !matches!(
        borrow_tagged(cell, "DataValue")?.value,
        ScriptValue::Color(_)
    ) {
        return Ok(());
    }
    let channel = checked_integer_vm(ctx, value)?;
    borrow_tagged_mut(cell, "DataValue")?.set_color_channel(shift, channel);
    Ok(())
}

fn data_value_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let handler: std::result::Result<HostFn, HostError> = ctx.with_namecall_method(|method| {
        let f: HostFn = match method {
            Some(b"isNumber") => data_value_is_number,
            Some(b"isString") => data_value_is_string,
            Some(b"isBoolean") => data_value_is_boolean,
            Some(b"isColor") => data_value_is_color,
            Some(other) => {
                return Err(HostError::new(format!(
                    "'{}' is not a valid index of DataValue",
                    String::from_utf8_lossy(other)
                )));
            }
            None => return Err(HostError::new("missing method name")),
        };
        Ok(f)
    });
    handler?(ctx)
}

fn data_value_is_number(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_data_value(ctx)?;
    let is = matches!(
        borrow_tagged(&cell, "DataValue")?.value,
        ScriptValue::Number(_)
    );
    ctx.push(is)?;
    Ok(1)
}

fn data_value_is_string(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_data_value(ctx)?;
    let is = matches!(
        borrow_tagged(&cell, "DataValue")?.value,
        ScriptValue::String(_) | ScriptValue::CoreString(_)
    );
    ctx.push(is)?;
    Ok(1)
}

fn data_value_is_boolean(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_data_value(ctx)?;
    let is = matches!(
        borrow_tagged(&cell, "DataValue")?.value,
        ScriptValue::Bool(_)
    );
    ctx.push(is)?;
    Ok(1)
}

fn data_value_is_color(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_data_value(ctx)?;
    let is = matches!(
        borrow_tagged(&cell, "DataValue")?.value,
        ScriptValue::Color(_)
    );
    ctx.push(is)?;
    Ok(1)
}

pub(super) fn create_data_value_vm(vm: &mut vm::Vm, value: ScriptValue) -> Result<vm::AnyUserData> {
    ensure_data_value_tag(vm).map_err(Error::from)?;
    let charge = HostMemoryCharge::for_vm(vm, host_bytes(&value))?;
    let scripted = ScriptedDataValue { value, charge };
    vm.create_userdata_tagged(scripted, userdata_tags::DATA_VALUE)
        .map_err(Error::from)
}

#[cfg(test)]
pub(super) fn create_data_value(lua: &Lua, value: ScriptValue) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_data_value_tag(vm).map_err(Error::from))?;
    let scripted = ScriptedDataValue::new(lua, value)?;
    lua.create_tagged_userdata(scripted, userdata_tags::DATA_VALUE)
}

fn push_new_data_value(
    ctx: &mut HostCtx<'_>,
    value: ScriptValue,
) -> std::result::Result<usize, HostError> {
    ensure_data_value_tag(ctx)?;
    let scripted = ScriptedDataValue::new_vm(ctx, value)?;
    push_tagged_userdata(ctx, scripted, userdata_tags::DATA_VALUE)
}

fn data_value_new_number(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    push_new_data_value(ctx, ScriptValue::Number(0.0))
}

fn data_value_new_string(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    push_new_data_value(ctx, ScriptValue::String(String::new()))
}

fn data_value_new_boolean(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    push_new_data_value(ctx, ScriptValue::Bool(false))
}

fn data_value_new_color(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    push_new_data_value(ctx, ScriptValue::Color(0))
}

pub(super) fn install_data_value_global(lua: &Lua) -> Result<()> {
    lua.with_vm(|vm| {
        let mut install = || -> std::result::Result<(), vm::Error> {
            let table = vm.create_table()?;
            for (name, function) in [
                ("number", data_value_new_number as HostFn),
                ("string", data_value_new_string),
                ("boolean", data_value_new_boolean),
                ("color", data_value_new_color),
            ] {
                let f = userdata_tags::create_guarded_host_function(vm, name, function)?;
                table.set(vm, name, f)?;
            }
            table.set_readonly(vm, true)?;
            let globals = vm.globals()?;
            globals.set(vm, "DataValue", table)
        };
        install().map_err(Error::from)
    })
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use crate::vm::ScriptVm;
    use crate::vm::host_memory_budget::HostMemoryBudget;

    #[test]
    fn data_value_string_rejects_over_budget_strings_without_updating_value() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        HostMemoryBudget::install(vm.lua(), 512).unwrap();
        let (ok, err, kept): (bool, String, String) = vm
            .lua()
            .load(
                r#"
                local dv = DataValue.string()
                dv.value = "ok"
                local big = string.rep("x", 1024)
                local ok, err = pcall(function()
                    dv.value = big
                end)
                return ok, tostring(err), dv.value
                "#,
            )
            .eval()
            .unwrap();
        assert!(!ok, "oversized DataValue string assignment must fail");
        assert!(
            err.contains("host memory budget"),
            "expected host memory budget error, got: {err}"
        );
        assert_eq!(kept, "ok", "failed assignment must keep previous value");
    }

    #[test]
    fn data_value_invalid_index_tostring_preserves_renderer_loan() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let mut factory = nux_render_api::PersistentFactory::new(nux_render_api::NullFactory);
        let mut renderer = nux_render_api::NullRenderer;
        let table: crate::luau::Table = vm
            .lua()
            .load(
                r#"
                return {
                    draw = function(self, renderer)
                        local dv = DataValue.number()
                        local key = setmetatable({}, {
                            __tostring = function()
                                renderer:save()
                                renderer:restore()
                                return "bad_key_with_loan"
                            end,
                        })
                        local ok, err = pcall(function()
                            return dv[key]
                        end)
                        assert(not ok, "expected invalid index error")
                        assert(
                            string.find(tostring(err), "'bad_key_with_loan' is not a valid index of DataValue", 1, true),
                            "expected invalid index error from __tostring with active loan, got: " .. tostring(err)
                        )
                    end,
                }
                "#,
            )
            .eval()
            .unwrap();
        vm.renderer_bindings
            .call_draw(&table, &mut factory, &mut renderer, None)
            .unwrap();
    }

    #[test]
    fn data_value_string_accepts_large_native_luau_integers_without_precision_loss() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let (int_value, float_value, neg_zero_value): (String, String, String) = vm
            .lua()
            .load(
                r#"
                local dv = DataValue.string()
                local b = buffer.create(8)
                -- 2^53 + 3 = 9007199254740995 (not exactly representable as f64)
                -- Little-endian bytes of 0x0020_0000_0000_0003:
                buffer.writeu32(b, 0, 3)
                buffer.writeu32(b, 4, 0x00200000)
                local big = buffer.readinteger(b, 0)
                assert(typeof(big) == 'integer', 'expected integer, got ' .. typeof(big))
                dv.value = big
                local int_s = dv.value
                dv.value = 0.0000001
                local float_s = dv.value
                dv.value = -0.0
                return int_s, float_s, dv.value
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(int_value, "9007199254740995");
        assert_eq!(float_value, "0.0000001");
        assert_eq!(neg_zero_value, "0");
    }

    #[test]
    fn data_value_number_normalizes_numeric_negative_zero_but_preserves_string_coercion() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let (inv_num, inv_str): (f64, f64) = vm
            .lua()
            .load(
                r#"
                local dv = DataValue.number()
                dv.value = -0.0
                local inv_num = 1 / dv.value
                dv.value = "-0.0"
                local inv_str = 1 / dv.value
                return inv_num, inv_str
                "#,
            )
            .eval()
            .unwrap();
        assert!(
            inv_num.is_infinite() && inv_num.is_sign_positive(),
            "numeric -0.0 must normalize to +0.0 (1 / dv.value == +inf), got {inv_num}"
        );
        assert!(
            inv_str.is_infinite() && inv_str.is_sign_negative(),
            "string '-0.0' coercion must preserve -0.0 (1 / dv.value == -inf), got {inv_str}"
        );
    }

    #[test]
    fn data_converter_reading_nil_input_value_raises_invalid_index_error() {
        use crate::luau::Table;
        use crate::vm::LuaScriptInstance;
        use nux_runtime::{ScriptDataConverterMethod, ScriptInstance, ScriptValue};

        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let table: Table = vm
            .lua()
            .load(
                r#"
                return {
                    convert = function(self, input)
                        local v = input.value
                        local out = DataValue.string()
                        out.value = tostring(v)
                        return out
                    end,
                }
                "#,
            )
            .eval()
            .unwrap();
        let mut converter = LuaScriptInstance::new(table);
        let err = converter
            .call_data_converter(ScriptDataConverterMethod::Convert, ScriptValue::Nil)
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("'value' is not a valid index of DataValue"),
            "reading .value on ScriptValue::Nil converter input must raise invalid-index error, got: {err}"
        );
    }

    #[test]
    fn data_value_string_compacts_numeric_formatting_capacity_for_host_budget() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let budget = crate::vm::host_memory_budget::HostMemoryBudget::for_lua(vm.lua()).unwrap();
        let baseline = budget.used();
        crate::vm::host_memory_budget::HostMemoryBudget::install(vm.lua(), baseline + 3).unwrap();
        let (str_val, num_val): (String, String) = vm
            .lua()
            .load(
                r#"
                local dv = DataValue.string()
                dv.value = "1.5"
                local a = dv.value
                dv.value = 1.5
                local b = dv.value
                return a, b
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(str_val, "1.5");
        assert_eq!(num_val, "1.5");
    }

    #[test]
    fn data_value_invalid_index_respects_vm_memory_budget_for_long_keys() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let lua = vm.lua();
        let big = lua.create_string(vec![b'k'; 64 * 1024]);
        lua.globals().set("big", big).unwrap();
        let read_bad = lua
            .load(
                r#"
                local dv = DataValue.number()
                return dv[big]
                "#,
            )
            .into_function()
            .unwrap();
        let used = lua.used_memory();
        // Enough headroom for small call frames and the DataValue userdata, but
        // far less than copying the 64 KiB invalid key into a formatted error.
        lua.set_memory_limit(used + 8 * 1024).unwrap();
        let err = read_bad.call::<crate::luau::Value>(()).unwrap_err();
        assert!(
            matches!(err, crate::luau::Error::MemoryError(_))
                || err.to_string().contains("not enough memory"),
            "expected VM memory error for over-budget invalid DataValue key, got: {err:?}"
        );
    }
}
