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
        if (!ctx.isRecording() && !ctx.supportsDirectScriptPasses()) || !ctx.exposesTarget() {
            return Ok(None);
        }
    }
    const KEY: &str = "rive.gpuTarget";
    if let Some(target) = lua.named_registry_value::<Option<AnyUserData>>(KEY)? {
        return Ok(Some(target));
    }
    let target = create_ore_userdata(lua, Target, userdata_tags::ORE_TARGET)?;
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

const ORE_TARGET_METHODS_KEY: &str = "nuxie.ore.target.methods";

pub(super) fn install_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    install_methods_and_meta_tag(
        vm,
        userdata_tags::ORE_TARGET,
        ORE_TARGET_METHODS_KEY,
        &[("beginRenderPass", ore_target_begin_render_pass as HostFn)],
        &[
            ("__index", ore_target_index as HostFn),
            ("__namecall", ore_target_namecall),
        ],
    )
}

fn check_target(ctx: &mut HostCtx<'_>) -> std::result::Result<Rc<RefCell<Target>>, HostError> {
    check_tagged_userdata::<Target>(ctx, 1, userdata_tags::ORE_TARGET, "GPUTarget")
}

fn ore_target_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let _cell = check_target(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"sampleCount".len())? else {
        return push_cached_method(ctx, ORE_TARGET_METHODS_KEY, key);
    };
    enum TargetProp {
        Num(f64),
        Str(&'static str),
        View(Option<vm::AnyUserData>),
        Method,
    }
    let key_slice = key_bytes.as_slice();
    let prop = with_lent_lua_result(ctx, |lua| {
        Ok(match key_slice {
            b"width" => TargetProp::Num(f64::from(
                read_texture(lua, |texture| texture.width())?.unwrap_or(0),
            )),
            b"height" => TargetProp::Num(f64::from(
                read_texture(lua, |texture| texture.height())?.unwrap_or(0),
            )),
            b"format" => TargetProp::Str(format_string(
                read_texture(lua, |texture| texture.format())?
                    .unwrap_or(TextureFormat::rgba8unorm),
            )),
            b"sampleCount" => TargetProp::Num(f64::from(
                read_texture(lua, |texture| texture.sampleCount())?.unwrap_or(1),
            )),
            b"view" => TargetProp::View(match view(lua)? {
                Some(resource) => Some(
                    create_texture_view(
                        lua,
                        TextureView {
                            resource,
                            retained_image: None,
                            follows: None,
                            charge: None,
                        },
                    )?
                    .raw()
                    .clone(),
                ),
                None => None,
            }),
            _ => TargetProp::Method,
        })
    })?;
    match prop {
        TargetProp::Num(n) => {
            ctx.push(n)?;
            Ok(1)
        }
        TargetProp::Str(s) => {
            let s = ctx.create_string(s.as_bytes())?;
            ctx.push(s)?;
            Ok(1)
        }
        TargetProp::View(Some(ud)) => {
            ctx.push(ud)?;
            Ok(1)
        }
        TargetProp::View(None) => {
            ctx.push(vm::Value::Nil)?;
            Ok(1)
        }
        TargetProp::Method => push_cached_method(ctx, ORE_TARGET_METHODS_KEY, key),
    }
}

fn ore_target_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"beginRenderPass" => ore_target_begin_render_pass(ctx),
        _ => Err(missing_method_err("GPUTarget", &method)),
    }
}

fn ore_target_begin_render_pass(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let _cell = check_target(ctx)?;
    let descriptor = ctx.value(2)?;
    let (vm, mut loan) = ctx.vm_and_loan();
    let pass = with_lent_lua_result(vm, |lua| {
        let context = super::canvas::check_begin_pass(lua, "GPUTarget")?;
        let descriptor = lua.from_vm_value(descriptor)?;
        let table = Table::from_lua(descriptor, lua)?;
        let target = context.safe_borrow_mut()?.targetView();
        // luaur propagates errors as Result: the owned view drops on every
        // error path, including descriptor callbacks and stale-view errors.
        Ok(super::canvas::begin_pass(
            lua,
            &mut loan,
            "GPUTarget",
            target.as_ref().map(|view| (view, None)),
            true,
            &table,
        )?
        .raw()
        .clone())
    })?;
    ctx.push(pass)?;
    Ok(1)
}
