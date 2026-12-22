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

const ORE_TARGET_METHODS_KEY: &str = "nuxie.ore.target.methods";
const ORE_TARGET_METHODS: &[(&str, HostFn)] = &[("beginRenderPass", ore_target_begin_render_pass)];

pub(super) fn install_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    install_methods_and_meta_tag(
        vm,
        userdata_tags::ORE_TARGET,
        ORE_TARGET_METHODS_KEY,
        ORE_TARGET_METHODS,
        &[
            ("__index", ore_target_index as HostFn),
            ("__namecall", ore_target_namecall),
        ],
    )
}

fn check_target(ctx: &mut HostCtx<'_>) -> std::result::Result<Rc<RefCell<Target>>, HostError> {
    check_tagged_userdata::<Target>(ctx, 1, userdata_tags::ORE_TARGET, "GPUTarget")
}

fn view_vm(vm: &mut vm::Vm) -> std::result::Result<Option<AnyResourceHandle>, HostError> {
    let Some(context) = optional_context_vm(vm)? else {
        return Ok(None);
    };
    Ok(context.safe_borrow_mut().map_err(Error::into_host)?.targetView())
}

fn ore_target_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let _cell = check_target(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"sampleCount".len())? else {
        return push_cached_method(ctx, ORE_TARGET_METHODS_KEY, key);
    };
    let key_slice = key_bytes.as_slice();
    if !matches!(
        key_slice,
        b"width" | b"height" | b"format" | b"sampleCount" | b"view"
    ) {
        return push_cached_method(ctx, ORE_TARGET_METHODS_KEY, key);
    }
    let view = view_vm(ctx)?;
    if key_slice == b"view" {
        match view {
            Some(resource) => {
                super::ensure_ore_tags(ctx)?;
                let ud = userdata_tags::create_tagged_userdata(
                    ctx,
                    TextureView {
                        resource,
                        retained_image: None,
                        follows: None,
                        charge: None,
                    },
                    userdata_tags::ORE_TEXTURE_VIEW,
                )?;
                ctx.push(ud)?;
            }
            None => ctx.push(vm::Value::Nil)?,
        }
        return Ok(1);
    }
    let tex = view
        .as_ref()
        .map(|v| viewed_texture(v).map_err(Error::into_host))
        .transpose()?;
    match key_slice {
        b"width" => ctx.push(f64::from(tex.and_then(|t| t.width()).unwrap_or(0)))?,
        b"height" => ctx.push(f64::from(tex.and_then(|t| t.height()).unwrap_or(0)))?,
        b"sampleCount" => ctx.push(f64::from(tex.and_then(|t| t.sampleCount()).unwrap_or(1)))?,
        _ => {
            let fmt = tex
                .and_then(|t| t.format())
                .unwrap_or(TextureFormat::rgba8unorm);
            let s = ctx.create_string(format_string(fmt).as_bytes())?;
            ctx.push(s)?;
        }
    }
    Ok(1)
}

fn ore_target_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    userdata_tags::dispatch_namecall(ctx, "GPUTarget", ORE_TARGET_METHODS)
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
