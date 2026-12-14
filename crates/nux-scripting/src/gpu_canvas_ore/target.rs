//! Stateless GPUTarget userdata, read live from the script's ORE context.
use super::*;
use crate::SafeRefCell;
use crate::luau::FromLua;

pub(super) struct Target;

pub(crate) fn target_userdata(lua: &Lua) -> Result<Option<AnyUserData>> {
    let Some(context) = RendererBindings::for_lua(lua).and_then(|b| b.ore_context()) else {
        return Ok(None);
    };
    {
        let ctx = context.safe_borrow()?;
        if !ctx.isRecording() || !ctx.exposesTarget() {
            return Ok(None);
        }
    }
    const KEY: &str = "rive.gpuTarget";
    if let Some(target) = lua.named_registry_value::<Option<AnyUserData>>(KEY)? {
        return Ok(Some(target));
    }
    let target = lua.create_userdata(Target)?;
    lua.set_named_registry_value(KEY, target.clone())?;
    Ok(Some(target))
}

fn view(lua: &Lua) -> Result<Option<AnyResourceHandle>> {
    let Some(context) = RendererBindings::for_lua(lua).and_then(|b| b.ore_context()) else {
        return Ok(None);
    };
    Ok(context.safe_borrow_mut()?.targetView())
}

/// Read the target view's texture; `None` when the host exposes no view.
fn read_texture<R>(
    lua: &Lua,
    read: impl FnOnce(&AnyResourceHandle) -> Option<R>,
) -> Result<Option<R>> {
    let Some(view) = view(lua)? else {
        return Ok(None);
    };
    Ok(read(viewed_texture(&view)?))
}

impl UserData for Target {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("width", |lua, _| {
            Ok(read_texture(lua, |texture| texture.width())?.unwrap_or(0))
        });
        fields.add_field_method_get("height", |lua, _| {
            Ok(read_texture(lua, |texture| texture.height())?.unwrap_or(0))
        });
        fields.add_field_method_get("format", |lua, _| {
            Ok(format_string(
                read_texture(lua, |texture| texture.format())?.unwrap_or(TextureFormat::rgba8unorm),
            ))
        });
        fields.add_field_method_get("sampleCount", |lua, _| {
            Ok(read_texture(lua, |texture| texture.sampleCount())?.unwrap_or(1))
        });
        fields.add_field_method_get("view", |lua, _| {
            view(lua)?
                .map(|resource| {
                    lua.create_userdata(TextureView {
                        resource,
                        retained_image: None,
                        follows: None,
                        charge: None,
                    })
                })
                .transpose()
        });
    }
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_lent("beginRenderPass", |lua, _, mut loan, descriptor: Value| {
            let context = super::canvas::check_begin_pass(lua, "GPUTarget")?;
            let table = Table::from_lua(descriptor, lua)?;
            let target = context.safe_borrow_mut()?.targetView();
            // luaur propagates errors as Result: the owned view drops on every
            // error path, including descriptor callbacks and stale-view errors.
            super::canvas::begin_pass(
                lua,
                &mut loan,
                "GPUTarget",
                target.as_ref().map(|view| (view, None)),
                true,
                &table,
            )
        });
    }
}
