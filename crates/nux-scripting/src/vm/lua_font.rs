//! Direct retained owner for scripted Font values.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{Error, Lua, Result, with_lent_vm_result};
use nux_runtime::source::{
    renderer::to_render_raw_path,
    text::font_hb::HbFont,
    text_engine::{Coord, Feature, FontRef},
};
use nux_runtime::{HostOwnerToken, RuntimeFontAssetOwners, ScriptFont};

use super::host_memory_budget::HostMemoryCharge;
use super::userdata_tags::{
    self, borrow_tagged, check_tagged_userdata, create_tagged_userdata_vm, get_arg,
};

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

struct FontTagInstalled;

fn ensure_font_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<FontTagInstalled>().is_some() {
        return Ok(());
    }
    let mt = vm.create_table()?;
    let index_fn = userdata_tags::create_guarded_host_function(vm, "Font.__index", font_index)?;
    let namecall_fn =
        userdata_tags::create_guarded_host_function(vm, "Font.__namecall", font_namecall)?;
    mt.raw_set(vm, "__index", index_fn)?;
    mt.raw_set(vm, "__namecall", namecall_fn)?;
    mt.set_readonly(vm, true)?;
    userdata_tags::install_builtin_tag_metatable(vm, userdata_tags::FONT, &mt)?;
    vm.set_app_data(FontTagInstalled);
    Ok(())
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

fn check_font(ctx: &mut HostCtx<'_>) -> std::result::Result<Rc<RefCell<ScriptedFont>>, HostError> {
    check_tagged_userdata::<ScriptedFont>(ctx, 1, userdata_tags::FONT, "Font")
}

fn tag_from_bytes(bytes: &[u8]) -> std::result::Result<u32, HostError> {
    let bytes: [u8; 4] = bytes.try_into().map_err(|_| {
        HostError::new(format!(
            "'{}' is not a four letter tag",
            String::from_utf8_lossy(bytes)
        ))
    })?;
    Ok(u32::from_be_bytes(bytes))
}

fn tag_table(
    vm: &mut vm::Vm,
    table: Option<vm::Table>,
) -> std::result::Result<Vec<(u32, f64)>, HostError> {
    let mut values = Vec::new();
    if let Some(table) = table {
        for (key, value) in table.pairs::<vm::Value, vm::Value>(vm)? {
            let vm::Value::String(key) = key else {
                return Err(HostError::new("font tags are four letter strings"));
            };
            let key_bytes = key.as_bytes(vm)?;
            let tag = tag_from_bytes(&key_bytes)?;
            let value = vm
                .coerce_number(&value)?
                .ok_or_else(|| HostError::new("expected number"))?;
            values.push((tag, value));
        }
    }
    Ok(values)
}

fn font_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_font(ctx)?;
    let key_bytes = get_arg::<Vec<u8>>(ctx, 2)?;
    let font = borrow_tagged(&cell, "Font")?
        .native()
        .map_err(Error::into_host)?;
    match key_bytes.as_slice() {
        b"ascent" => {
            let ascent = with_lent_vm_result(ctx, move || Ok(font.line_metrics().ascent))?;
            ctx.push(f64::from(ascent))?;
            Ok(1)
        }
        b"descent" => {
            let descent = with_lent_vm_result(ctx, move || Ok(font.line_metrics().descent))?;
            ctx.push(f64::from(descent))?;
            Ok(1)
        }
        b"capHeight" => {
            let cap_height = with_lent_vm_result(ctx, move || Ok(font.line_metrics().cap_height))?;
            ctx.push(f64::from(cap_height))?;
            Ok(1)
        }
        b"xHeight" => {
            let x_height = with_lent_vm_result(ctx, move || Ok(font.line_metrics().x_height))?;
            ctx.push(f64::from(x_height))?;
            Ok(1)
        }
        b"weight" => {
            let weight = with_lent_vm_result(ctx, move || Ok(font.get_weight()))?;
            ctx.push(f64::from(weight))?;
            Ok(1)
        }
        b"isItalic" => {
            let is_italic = with_lent_vm_result(ctx, move || Ok(font.is_italic()))?;
            ctx.push(is_italic)?;
            Ok(1)
        }
        b"axes" => {
            let axes_data = with_lent_vm_result(ctx, move || {
                let count = font.get_axis_count();
                let mut out = Vec::with_capacity(usize::from(count));
                for i in 0..count {
                    out.push(font.get_axis(i));
                }
                Ok(out)
            })?;
            let axes = ctx.create_table()?;
            for axis in axes_data {
                let row = ctx.create_table()?;
                let tag_str = ctx.create_string(axis.tag.to_be_bytes())?;
                row.raw_set(ctx, "tag", tag_str)?;
                row.raw_set(ctx, "min", f64::from(axis.min))?;
                row.raw_set(ctx, "default", f64::from(axis.def))?;
                row.raw_set(ctx, "max", f64::from(axis.max))?;
                axes.raw_push(ctx, row)?;
            }
            ctx.push(axes)?;
            Ok(1)
        }
        b"features" => {
            let feature_tags = with_lent_vm_result(ctx, move || Ok(font.features()))?;
            let table = ctx.create_table()?;
            for feature in feature_tags {
                let tag_str = ctx.create_string(feature.to_be_bytes())?;
                table.raw_push(ctx, tag_str)?;
            }
            ctx.push(table)?;
            Ok(1)
        }
        _ => {
            with_lent_vm_result(ctx, move || {
                drop(font);
                Ok(())
            })?;
            Err(HostError::new(format!(
                "'{}' is not a valid index of Font",
                String::from_utf8_lossy(&key_bytes)
            )))
        }
    }
}

fn font_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx.namecall_method().unwrap_or_default();
    let cell = check_font(ctx)?;
    let font = borrow_tagged(&cell, "Font")?
        .native()
        .map_err(Error::into_host)?;
    match method.as_slice() {
        b"lineHeight" => {
            let size = match get_arg::<f32>(ctx, 2) {
                Ok(size) => size,
                Err(error) => {
                    let _ = with_lent_vm_result(ctx, || {
                        drop(font);
                        Ok(())
                    });
                    return Err(error);
                }
            };
            let height =
                with_lent_vm_result(ctx, move || Ok(font.descent(size) - font.ascent(size)))?;
            ctx.push(f64::from(height))?;
            Ok(1)
        }
        b"hasGlyph" => {
            let value = match ctx.value(2) {
                Ok(value) => value,
                Err(error) => {
                    let _ = with_lent_vm_result(ctx, || {
                        drop(font);
                        Ok(())
                    });
                    return Err(error);
                }
            };
            let codepoint =
                match super::lua_color::required_unsigned_vm(ctx, Some(&value), "codepoint") {
                    Ok(codepoint) => codepoint,
                    Err(error) => {
                        let _ = with_lent_vm_result(ctx, || {
                            drop(font);
                            Ok(())
                        });
                        return Err(error);
                    }
                };
            let has = with_lent_vm_result(ctx, move || Ok(font.has_glyph(codepoint)))?;
            ctx.push(has)?;
            Ok(1)
        }
        b"axisValue" => {
            let bytes = match get_arg::<Vec<u8>>(ctx, 2) {
                Ok(bytes) => bytes,
                Err(error) => {
                    let _ = with_lent_vm_result(ctx, || {
                        drop(font);
                        Ok(())
                    });
                    return Err(error);
                }
            };
            let axis_tag = match tag_from_bytes(&bytes) {
                Ok(axis_tag) => axis_tag,
                Err(error) => {
                    let _ = with_lent_vm_result(ctx, || {
                        drop(font);
                        Ok(())
                    });
                    return Err(error);
                }
            };
            let axis_val = with_lent_vm_result(ctx, move || Ok(font.get_axis_value(axis_tag)))?;
            ctx.push(f64::from(axis_val))?;
            Ok(1)
        }
        b"withOptions" => {
            let parsed = (|| -> std::result::Result<(Vec<Coord>, Vec<Feature>), HostError> {
                let coords_table = match ctx.value(2)? {
                    vm::Value::Nil => None,
                    vm::Value::Table(table) => Some(table),
                    _ => return Err(ctx.type_error(2, "table")),
                };
                let features_table = match ctx.value(3)? {
                    vm::Value::Nil => None,
                    vm::Value::Table(table) => Some(table),
                    _ => return Err(ctx.type_error(3, "table")),
                };
                let coords = tag_table(ctx, coords_table)?
                    .into_iter()
                    .map(|(axis, value)| Coord {
                        axis,
                        value: value as f32,
                    })
                    .collect();
                let features = tag_table(ctx, features_table)?
                    .into_iter()
                    .map(|(tag, value)| Feature {
                        tag,
                        value: (value as i64) as u32,
                    })
                    .collect();
                Ok((coords, features))
            })();
            let (coords, features) = match parsed {
                Ok(parsed) => parsed,
                Err(error) => {
                    let _ = with_lent_vm_result(ctx, || {
                        drop(font);
                        Ok(())
                    });
                    return Err(error);
                }
            };
            let variant_bytes = font
                .as_any()
                .downcast_ref::<HbFont>()
                .map(|hb| hb.variant_bytes_bound(coords.len(), features.len()));
            let charge = match variant_bytes {
                Some(bytes) => match HostMemoryCharge::for_vm(ctx, bytes) {
                    Ok(charge) => Some(charge),
                    Err(error) => {
                        let _ = with_lent_vm_result(ctx, || {
                            drop(font);
                            Ok(())
                        });
                        return Err(error.into_host());
                    }
                },
                None => None,
            };
            let variant = with_lent_vm_result(ctx, || {
                let variant = match (font.as_any().downcast_ref::<HbFont>(), charge) {
                    // The variant's own axis and feature tables are charged
                    // before it is made, and kept with it alone; the bytes'
                    // owner it shares with its source is kept beside it.
                    (Some(hb), Some(charge)) => {
                        hb.with_options_owned(&coords, &features, HostOwnerToken::new(charge))
                    }
                    _ => font.with_options(&coords, &features),
                };
                drop(font);
                Ok(variant)
            })?;
            let ud = push_font_vm(ctx, variant)?;
            ctx.push(ud)?;
            Ok(1)
        }
        b"glyphPath" => {
            let glyph = (|| -> std::result::Result<u32, HostError> {
                let value = ctx.value(2)?;
                super::lua_color::required_unsigned_vm(ctx, Some(&value), "glyph")
            })();
            let glyph = match glyph {
                Ok(glyph) => glyph,
                Err(error) => {
                    let _ = with_lent_vm_result(ctx, || {
                        drop(font);
                        Ok(())
                    });
                    return Err(error);
                }
            };
            let raw_path = with_lent_vm_result(ctx, || {
                let path = font.get_path(glyph as u16);
                let raw = to_render_raw_path(&path);
                drop(font);
                Ok(raw)
            })?;
            let ud = super::lua_path::create_scripted_path_vm(
                ctx,
                super::lua_path::ScriptedPath::from_render_raw_path(raw_path),
            )?;
            ctx.push(ud)?;
            Ok(1)
        }
        _ => {
            with_lent_vm_result(ctx, || {
                drop(font);
                Ok(())
            })?;
            Err(HostError::new(format!(
                "{} is not a valid method of Font",
                String::from_utf8_lossy(&method)
            )))
        }
    }
}

fn font_decode(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let buffer = ctx.get::<vm::Buffer>(1)?;
    let len = buffer.len(ctx)?;
    // The decoded face keeps the font's bytes; charged before they
    // are copied out of the buffer, and kept by the face.
    let charge = HostMemoryCharge::for_vm(ctx, len).map_err(Error::into_host)?;
    let bytes = buffer.to_vec(ctx)?;
    let font = with_lent_vm_result(ctx, || {
        Ok(HbFont::decode_with_owner(
            &bytes,
            HostOwnerToken::new(charge),
        ))
    })?;
    match font {
        Some(font) => {
            let ud = push_font_vm(ctx, font)?;
            ctx.push(ud)?;
            Ok(1)
        }
        None => {
            ctx.push(vm::Value::Nil)?;
            Ok(1)
        }
    }
}

pub(super) fn register(lua: &Lua) -> Result<()> {
    lua.with_vm(|vm| {
        let table = vm.create_table()?;
        let decode_fn =
            userdata_tags::create_guarded_host_function(vm, "Font.decode", font_decode)?;
        table.raw_set(vm, "decode", decode_fn)?;
        vm.globals()?.raw_set(vm, "Font", table)?;
        Ok(())
    })
}

pub(super) fn set_font_asset_owners(lua: &Lua, owners: Arc<RuntimeFontAssetOwners>) {
    ScriptedFontAssetOwners::set(lua, owners);
}

fn push_font_vm(vm: &mut vm::Vm, font: FontRef) -> std::result::Result<vm::AnyUserData, HostError> {
    if let Err(error) = ensure_font_tag(vm) {
        let _ = with_lent_vm_result(vm, || {
            drop(font);
            Ok(())
        });
        return Err(error.into());
    }
    create_tagged_userdata_vm(vm, ScriptedFont::from_native(font), userdata_tags::FONT)
}
