//! Direct retained owner for scripted Font values.

use std::sync::Arc;

use crate::luau::{
    AnyUserData, Buffer, Error, Function, Lua, MultiValue, Result, Table, UserData, UserDataFields,
    UserDataMethods, Value,
};
use nuxie_runtime::source::{
    renderer::to_render_raw_path,
    text::font_hb::HbFont,
    text_engine::{Coord, Feature, FontRef},
};
use nuxie_runtime::{HostOwnerToken, RuntimeFontAssetOwners, ScriptFont};

use super::host_memory_budget::HostMemoryCharge;

#[derive(Clone, Default)]
struct ScriptedFontAssetOwners {
    _owners: Option<Arc<RuntimeFontAssetOwners>>,
}

impl ScriptedFontAssetOwners {
    fn set(lua: &Lua, owners: Arc<RuntimeFontAssetOwners>) {
        lua.set_app_data(Self {
            _owners: Some(owners),
        });
    }
}

/// Lua's opaque Font extern type. The Arc is the Rust counterpart of the
/// upstream `rcp<Font>` member and runs its destructor with the userdata.
///
/// A face `Font.decode` made keeps the charge for its bytes inside itself
/// (`HbFont::host_owner`), so the charge lives exactly as long as the face:
/// in this wrapper, a derived font, a Text's runs, a view-model property or
/// anything the runtime binds it to.
pub(super) struct ScriptedFont {
    font: ScriptFont,
}

impl ScriptedFont {
    pub(super) fn native(&self) -> Result<FontRef> {
        self.font
            .native_font()
            .ok_or_else(|| Error::runtime("Font is empty."))
    }
    pub(super) fn from_native(font: FontRef) -> Self {
        Self {
            font: ScriptFont::from_native_font(font),
        }
    }
}

fn tag(value: crate::luau::LuaString) -> Result<u32> {
    let bytes = value.as_bytes();
    let bytes: [u8; 4] = bytes.as_slice().try_into().map_err(|_| {
        Error::runtime(format!(
            "'{}' is not a four letter tag",
            value.to_string_lossy()
        ))
    })?;
    Ok(u32::from_be_bytes(bytes))
}
fn tag_table(lua: &Lua, table: Option<Table>) -> Result<Vec<(u32, f64)>> {
    let mut values = Vec::new();
    if let Some(table) = table {
        for pair in table.pairs::<Value, Value>() {
            let (key, value) = pair?;
            let Value::String(key) = key else {
                return Err(Error::runtime("font tags are four letter strings"));
            };
            let tag = tag(key)?;
            let value = lua
                .coerce_number(value)?
                .ok_or_else(|| Error::runtime("expected number"))?;
            values.push((tag, value));
        }
    }
    Ok(values)
}
impl UserData for ScriptedFont {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("ascent", |_, this| Ok(this.native()?.line_metrics().ascent));
        fields.add_field_method_get("descent", |_, this| {
            Ok(this.native()?.line_metrics().descent)
        });
        fields.add_field_method_get("capHeight", |_, this| {
            Ok(this.native()?.line_metrics().cap_height)
        });
        fields.add_field_method_get("xHeight", |_, this| {
            Ok(this.native()?.line_metrics().x_height)
        });
        fields.add_field_method_get("weight", |_, this| Ok(this.native()?.get_weight()));
        fields.add_field_method_get("isItalic", |_, this| Ok(this.native()?.is_italic()));
        fields.add_field_method_get("axes", |lua, this| {
            let font = this.native()?;
            let axes = lua.create_table();
            for i in 0..font.get_axis_count() {
                let axis = font.get_axis(i);
                let row = lua.create_table();
                row.set("tag", lua.create_string(axis.tag.to_be_bytes()))?;
                row.set("min", axis.min)?;
                row.set("default", axis.def)?;
                row.set("max", axis.max)?;
                axes.raw_push(row)?;
            }
            Ok(axes)
        });
        fields.add_field_method_get("features", |lua, this| {
            let table = lua.create_table();
            for feature in this.native()?.features() {
                table.raw_push(lua.create_string(feature.to_be_bytes()))?;
            }
            Ok(table)
        });
    }
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("lineHeight", |_, this, size: f32| {
            let font = this.native()?;
            Ok(font.descent(size) - font.ascent(size))
        });
        methods.add_method("hasGlyph", |lua, this, value: Value| {
            Ok(this
                .native()?
                .has_glyph(super::lua_color::required_unsigned(
                    lua,
                    Some(&value),
                    "codepoint",
                )?))
        });
        methods.add_method("axisValue", |_, this, value: crate::luau::LuaString| {
            Ok(this.native()?.get_axis_value(tag(value)?))
        });
        methods.add_method(
            "withOptions",
            |lua, this, (coords, features): (Option<Table>, Option<Table>)| {
                let coords: Vec<_> = tag_table(lua, coords)?
                    .into_iter()
                    .map(|(axis, value)| Coord {
                        axis,
                        value: value as f32,
                    })
                    .collect();
                let features: Vec<_> = tag_table(lua, features)?
                    .into_iter()
                    .map(|(tag, value)| Feature {
                        tag,
                        value: (value as i64) as u32,
                    })
                    .collect();
                let source = this.native()?;
                let variant = match source.as_any().downcast_ref::<HbFont>() {
                    // The variant's own axis and feature tables are charged
                    // before it is made, and kept with it alone; the bytes'
                    // owner it shares with its source is kept beside it.
                    Some(hb) => {
                        let charge = HostMemoryCharge::for_lua(
                            lua,
                            hb.variant_bytes_bound(coords.len(), features.len()),
                        )?;
                        hb.with_options_owned(&coords, &features, HostOwnerToken::new(charge))
                    }
                    None => source.with_options(&coords, &features),
                };
                push_font(lua, variant)
            },
        );
        methods.add_method("glyphPath", |lua, this, glyph: Value| {
            let glyph = super::lua_color::required_unsigned(lua, Some(&glyph), "glyph")?;
            let path = this.native()?.get_path(glyph as u16);
            super::lua_path::create_scripted_path(
                lua,
                super::lua_path::ScriptedPath::from_render_raw_path(to_render_raw_path(&path)),
            )
        });
    }
}

pub(super) fn register(lua: &Lua) -> Result<()> {
    let table = lua.create_table();
    table.set(
        "decode",
        lua.create_function(|lua, buffer: Buffer| {
            // The decoded face keeps the font's bytes; charged before they
            // are copied out of the buffer, and kept by the face.
            let charge = HostMemoryCharge::for_lua(lua, buffer.len())?;
            HbFont::decode_with_owner(&buffer.to_vec(), HostOwnerToken::new(charge))
                .map(|font| push_font(lua, font))
                .transpose()
        })?,
    )?;
    lua.globals().set("Font", table)
}

pub(super) fn set_font_asset_owners(lua: &Lua, owners: Arc<RuntimeFontAssetOwners>) {
    ScriptedFontAssetOwners::set(lua, owners);
}

pub(super) fn push_font(lua: &Lua, font: FontRef) -> Result<AnyUserData> {
    let userdata = lua.create_userdata(ScriptedFont::from_native(font))?;
    prepare_font(lua, &userdata)?;
    Ok(userdata)
}
fn prepare_font(lua: &Lua, userdata: &AnyUserData) -> Result<()> {
    source_metatable(
        lua,
        userdata,
        "Font",
        &[
            "ascent",
            "descent",
            "capHeight",
            "xHeight",
            "weight",
            "isItalic",
            "axes",
            "features",
        ],
        &[
            "lineHeight",
            "hasGlyph",
            "axisValue",
            "withOptions",
            "glyphPath",
        ],
        None,
        |userdata| {
            userdata.borrow::<ScriptedFont>()?.native()?;
            Ok(())
        },
    )
}

// Keep typed luaur storage while matching upstream's strict index and
// namecall-only method surface. The original dispatcher is retained privately.
fn source_dispatcher(lua: &Lua, userdata: &AnyUserData, key: &str) -> Result<Function> {
    let metatable: Table = lua.getmetatable(userdata.clone())?;
    metatable.raw_get(key)
}

pub(super) fn source_metatable(
    lua: &Lua,
    userdata: &AnyUserData,
    name: &'static str,
    fields: &'static [&'static str],
    methods: &'static [&'static str],
    setters: Option<&'static [&'static str]>,
    validate: fn(&AnyUserData) -> Result<()>,
) -> Result<()> {
    let metatable: Table = lua.getmetatable(userdata.clone())?;
    if metatable.is_readonly() {
        return Ok(());
    }
    let index: Function = metatable.get("__index")?;
    // Lua owns these references. Capturing a strong luaur Function in a Rust
    // callback would retain the VM (and the originating coroutine) in a cycle.
    metatable.raw_set("__rive_source_index", index)?;
    metatable.set(
        "__index",
        lua.create_function_lent(move |lua, loan, (userdata, key): (AnyUserData, Value)| {
            let key: crate::luau::LuaString = lua.unpack(key)?;
            validate(&userdata)?;
            let key = key.to_string_lossy();
            if !fields.contains(&key.as_str()) {
                return Err(Error::runtime(format!(
                    "'{key}' is not a valid index of {name}"
                )));
            }
            source_dispatcher(lua, &userdata, "__rive_source_index")?
                .call_with::<Value>(loan, (userdata, key))
        })?,
    )?;
    metatable.set(
        "__namecall",
        // The dispatchers pass on the loan their call carries: `Text:draw`
        // reaches the draw call's renderer through this `__namecall`.
        lua.create_function_lent(move |lua, mut loan, mut args: MultiValue| {
            // Seam rows R21 to R23: the running namecall method.
            let method = lua
                .namecall_method()
                .map(|m| String::from_utf8_lossy(&m).into_owned())
                .unwrap_or_default();
            let userdata: AnyUserData = lua.unpack(args.front().cloned().unwrap_or(Value::Nil))?;
            validate(&userdata)?;
            if !methods.contains(&method.as_str()) {
                return Err(Error::runtime(format!(
                    "{method} is not a valid method of {name}"
                )));
            }
            let function: Function = source_dispatcher(lua, &userdata, "__rive_source_index")?
                .call_with(crate::luau::reborrow_loan(&mut loan), (userdata, method))?;
            function.call_with::<MultiValue>(loan, std::mem::take(&mut args))
        })?,
    )?;
    if let Some(setters) = setters {
        let setter: Function = metatable.get("__newindex")?;
        metatable.raw_set("__rive_source_newindex", setter)?;
        metatable.set(
            "__newindex",
            lua.create_function_lent(
                move |lua, loan, (userdata, key, value): (AnyUserData, Value, Value)| {
                    let key: crate::luau::LuaString = lua.unpack(key)?;
                    let key = key.to_string_lossy();
                    validate(&userdata)?;
                    if !setters.contains(&key.as_str()) {
                        return Err(Error::runtime(format!(
                            "'{key}' is not a valid index of {name}"
                        )));
                    }
                    source_dispatcher(lua, &userdata, "__rive_source_newindex")?
                        .call_with::<()>(loan, (userdata, key, value))
                },
            )?,
        )?;
    }
    metatable.set_readonly(true);
    Ok(())
}
