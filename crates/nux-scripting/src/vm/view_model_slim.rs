//! Slim non-legacy `Context` userdata (replaces `view_model.rs` when
//! `legacy-runtime` is disabled in shipping `nux-capi` builds).
//! Preserves 100% of GPU Canvas Ore (`gpuCanvas`, `shader`, `gpuTarget`,
//! `features`, `pixelRatio`), 2D `canvas`, `image`, `blob`, `decodeImage`,
//! and `markNeedsUpdate`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::gpu_canvas::GpuCanvasContextBindings;
use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{AnyUserData, Error, Lua, Result, Table, reborrow_loan, with_lent_lua_result};
use nux_runtime::{ScriptValue, ScriptViewModel, ScriptedContextSource};

use super::userdata_tags::{
    self, HostFn, borrow_tagged, check_tagged_userdata, from_vm_arg, get_optional_string_arg,
    get_string_arg, install_method_table_tag, table_get_lent,
};

const MAX_CONTEXT_EMITTED_EVENTS: usize = 256;
const MAX_CONTEXT_EMITTED_EVENT_BYTES: usize = 64 * 1024;

struct ContextTagInstalled;

fn ensure_context_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<ContextTagInstalled>().is_some() {
        return Ok(());
    }
    install_method_table_tag(
        vm,
        userdata_tags::CONTEXT,
        &[
            ("viewModel", context_view_model as HostFn),
            ("rootViewModel", context_root_view_model),
            ("dataContext", context_data_context),
            ("markNeedsUpdate", context_mark_needs_update),
            ("image", context_image),
            ("blob", context_blob),
            ("decodeImage", context_decode_image),
            ("canvas", context_canvas),
            ("gpuCanvas", context_gpu_canvas),
            ("pixelRatio", context_pixel_ratio),
            ("gpuTarget", context_gpu_target),
            ("features", context_features),
            ("shader", context_shader),
            ("emit", context_emit),
            ("setCursor", context_set_cursor),
            ("size", context_size),
        ],
        &[("__namecall", context_namecall)],
    )?;
    vm.set_app_data(ContextTagInstalled);
    Ok(())
}

pub(super) fn create_scripted_context(lua: &Lua, context: ScriptedContext) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_context_tag(vm).map_err(Error::from))?;
    lua.create_tagged_userdata(context, userdata_tags::CONTEXT)
}

#[derive(Clone, Default)]
pub(super) struct ScriptedPropertyListenerOwner;

impl ScriptedPropertyListenerOwner {
    pub(super) fn dispose(&self) {}
}

#[derive(Clone, Default)]
pub(super) struct ScriptViewModelFrameContext {
    current_owner: Rc<RefCell<Option<ScriptedPropertyListenerOwner>>>,
}

pub(super) struct ScriptedPropertyOwnerScope {
    current_owner: Rc<RefCell<Option<ScriptedPropertyListenerOwner>>>,
    previous: Option<ScriptedPropertyListenerOwner>,
}

impl Drop for ScriptedPropertyOwnerScope {
    fn drop(&mut self) {
        if let Ok(mut current) = self.current_owner.try_borrow_mut() {
            *current = self.previous.take();
        }
    }
}

impl ScriptViewModelFrameContext {
    pub(super) fn for_lua(lua: &Lua) -> Self {
        lua.app_data_ref::<Self>()
            .map(|ctx| ctx.clone())
            .unwrap_or_default()
    }

    pub(super) fn enter_owner(
        &self,
        owner: ScriptedPropertyListenerOwner,
    ) -> ScriptedPropertyOwnerScope {
        let previous = self
            .current_owner
            .try_borrow_mut()
            .ok()
            .and_then(|mut slot| slot.replace(owner));
        ScriptedPropertyOwnerScope {
            current_owner: Rc::clone(&self.current_owner),
            previous,
        }
    }
}

pub(super) struct ScriptedContext {
    alive: Rc<Cell<bool>>,
    source: Rc<RefCell<Option<ScriptedContextSource>>>,
    mark_needs_update_requested: Rc<Cell<bool>>,
    emitted_events: Rc<RefCell<Vec<(String, ScriptValue)>>>,
    pending_cursor: Rc<RefCell<Option<Option<String>>>>,
    logical_size: Rc<Cell<(f32, f32)>>,
    gpu_canvas: Option<GpuCanvasContextBindings>,
    listener_owner: ScriptedPropertyListenerOwner,
}

impl ScriptedContext {
    #[cfg(test)]
    pub(super) fn new(
        lua: &Lua,
        model: Rc<RefCell<Option<ScriptViewModel>>>,
        parents: Vec<Option<ScriptViewModel>>,
        missing_requested_data: Rc<Cell<bool>>,
        gpu_canvas: Option<GpuCanvasContextBindings>,
    ) -> Self {
        Self::new_with_lifetime(
            lua,
            model,
            Rc::new(Cell::new(false)),
            parents,
            missing_requested_data,
            gpu_canvas,
            Rc::new(Cell::new(true)),
        )
    }

    pub(super) fn new_with_lifetime(
        _lua: &Lua,
        _model: Rc<RefCell<Option<ScriptViewModel>>>,
        _context_present: Rc<Cell<bool>>,
        _parents: Vec<Option<ScriptViewModel>>,
        _missing_requested_data: Rc<Cell<bool>>,
        gpu_canvas: Option<GpuCanvasContextBindings>,
        alive: Rc<Cell<bool>>,
    ) -> Self {
        Self {
            alive,
            source: Rc::new(RefCell::new(None)),
            mark_needs_update_requested: Rc::new(Cell::new(false)),
            emitted_events: Rc::new(RefCell::new(Vec::new())),
            pending_cursor: Rc::new(RefCell::new(None)),
            logical_size: Rc::new(Cell::new((0.0, 0.0))),
            gpu_canvas,
            listener_owner: ScriptedPropertyListenerOwner,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn new_with_lifetime_and_source(
        lua: &Lua,
        model: Rc<RefCell<Option<ScriptViewModel>>>,
        context_present: Rc<Cell<bool>>,
        parents: Vec<Option<ScriptViewModel>>,
        source: Rc<RefCell<Option<ScriptedContextSource>>>,
        missing_requested_data: Rc<Cell<bool>>,
        gpu_canvas: Option<GpuCanvasContextBindings>,
        alive: Rc<Cell<bool>>,
    ) -> Self {
        let mut ctx = Self::new_with_lifetime(
            lua,
            model,
            context_present,
            parents,
            missing_requested_data,
            gpu_canvas,
            alive,
        );
        ctx.source = source;
        ctx
    }

    pub(super) fn listener_owner(&self) -> ScriptedPropertyListenerOwner {
        self.listener_owner.clone()
    }

    pub(super) fn mark_needs_update_requested(&self) -> Rc<Cell<bool>> {
        Rc::clone(&self.mark_needs_update_requested)
    }

    pub(super) fn emitted_events(&self) -> Rc<RefCell<Vec<(String, ScriptValue)>>> {
        Rc::clone(&self.emitted_events)
    }

    pub(super) fn pending_cursor(&self) -> Rc<RefCell<Option<Option<String>>>> {
        Rc::clone(&self.pending_cursor)
    }

    pub(super) fn logical_size(&self) -> Rc<Cell<(f32, f32)>> {
        Rc::clone(&self.logical_size)
    }

    pub(super) fn source(&self) -> Rc<RefCell<Option<ScriptedContextSource>>> {
        Rc::clone(&self.source)
    }

    pub(super) fn clear_scripted_object(&self) {}

    pub(super) fn set_parents(&mut self, _parents: Vec<Option<ScriptViewModel>>) {}

    pub(super) fn failed_generator(&self) {
        self.alive.set(false);
    }

    fn require_live(&self, method: &str) -> Result<()> {
        if self.alive.get() {
            Ok(())
        } else {
            Err(Error::runtime(format!(
                "Context:{method}() called after script context expired"
            )))
        }
    }
}

fn check_context(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedContext>>, HostError> {
    check_tagged_userdata::<ScriptedContext>(ctx, 1, userdata_tags::CONTEXT, "Context")
}

fn context_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"viewModel" => context_view_model(ctx),
        b"rootViewModel" => context_root_view_model(ctx),
        b"dataContext" => context_data_context(ctx),
        b"markNeedsUpdate" => context_mark_needs_update(ctx),
        b"image" => context_image(ctx),
        b"blob" => context_blob(ctx),
        b"decodeImage" => context_decode_image(ctx),
        b"canvas" => context_canvas(ctx),
        b"gpuCanvas" => context_gpu_canvas(ctx),
        b"pixelRatio" => context_pixel_ratio(ctx),
        b"gpuTarget" => context_gpu_target(ctx),
        b"features" => context_features(ctx),
        b"shader" => context_shader(ctx),
        b"emit" => context_emit(ctx),
        b"setCursor" => context_set_cursor(ctx),
        b"size" => context_size(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of Context",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn context_view_model(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    borrow_tagged(&cell, "Context")?
        .require_live("viewModel")
        .map_err(Error::into_host)?;
    ctx.push(vm::Value::Nil)?;
    Ok(1)
}

fn context_root_view_model(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    borrow_tagged(&cell, "Context")?
        .require_live("rootViewModel")
        .map_err(Error::into_host)?;
    ctx.push(vm::Value::Nil)?;
    Ok(1)
}

fn context_data_context(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    borrow_tagged(&cell, "Context")?
        .require_live("dataContext")
        .map_err(Error::into_host)?;
    ctx.push(vm::Value::Nil)?;
    Ok(1)
}

fn context_mark_needs_update(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    let this = borrow_tagged(&cell, "Context")?;
    this.require_live("markNeedsUpdate")
        .map_err(Error::into_host)?;
    this.mark_needs_update_requested.set(true);
    Ok(0)
}

fn context_image(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    let name = get_string_arg(ctx, 2)?;
    borrow_tagged(&cell, "Context")?
        .require_live("image")
        .map_err(Error::into_host)?;
    let result = with_lent_lua_result(ctx, |lua| {
        let Some(identity) = super::lua_image::script_image_asset_named(lua, &name) else {
            super::lua_image::report_image_lookup_miss(lua, &name, false);
            return Ok(vm::Value::Nil);
        };
        match super::lua_image::create_asset_image(lua, identity)? {
            Some(ud) => Ok(vm::Value::UserData(ud.raw().clone())),
            None => {
                super::lua_image::report_image_lookup_miss(lua, &name, true);
                Ok(vm::Value::Nil)
            }
        }
    })?;
    ctx.push(result)?;
    Ok(1)
}

fn context_blob(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    let name = get_string_arg(ctx, 2)?;
    borrow_tagged(&cell, "Context")?
        .require_live("blob")
        .map_err(Error::into_host)?;
    let result = with_lent_lua_result(ctx, |lua| {
        let val = super::lua_blob::ScriptedBlobAssets::lookup(lua, &name)?;
        lua.to_vm_value(&val)
    })?;
    ctx.push(result)?;
    Ok(1)
}

fn context_decode_image(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    let encoded = ctx.get::<vm::Buffer>(2)?;
    borrow_tagged(&cell, "Context")?
        .require_live("decodeImage")
        .map_err(Error::into_host)?;
    let result = with_lent_lua_result(ctx, |lua| {
        let buffer = crate::luau::Buffer::wrap(lua, encoded);
        let promise = super::lua_image_decode::start(lua, buffer)?;
        Ok(promise.raw().clone())
    })?;
    ctx.push(result)?;
    Ok(1)
}

fn context_canvas(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    let descriptor = match ctx.value(2)? {
        vm::Value::Nil => None,
        vm::Value::Table(table) => Some(table),
        _ => return Err(ctx.type_error(2, "table")),
    };
    borrow_tagged(&cell, "Context")?
        .require_live("canvas")
        .map_err(Error::into_host)?;
    let (vm, mut loan) = ctx.vm_and_loan();
    let bindings =
        crate::luau::facade_app_data::<super::lua_renderer_library::RendererBindings>(vm)
            .ok_or_else(|| {
                Error::runtime(
                    "context:canvas() requires a RenderContext — call setRenderContext() first",
                )
                .into_host()
            })?;
    let (width, height) = match descriptor {
        Some(descriptor) => {
            let width_val =
                table_get_lent::<_, vm::Value>(&descriptor, vm, reborrow_loan(&mut loan), "width")?;
            let width = from_vm_arg::<Option<u32>>(vm, width_val)?.unwrap_or(0);
            let height_val = table_get_lent::<_, vm::Value>(
                &descriptor,
                vm,
                reborrow_loan(&mut loan),
                "height",
            )?;
            let height = from_vm_arg::<Option<u32>>(vm, height_val)?.unwrap_or(0);
            (width, height)
        }
        None => (0, 0),
    };
    let canvas = with_lent_lua_result(vm, |lua| {
        Ok(
            super::lua_canvas::ScriptedCanvas::create(lua, bindings, width, height)?
                .raw()
                .clone(),
        )
    })?;
    ctx.push(canvas)?;
    Ok(1)
}

fn context_gpu_canvas(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    let descriptor = match ctx.value(2)? {
        vm::Value::Nil => None,
        vm::Value::Table(table) => Some(table),
        _ => return Err(ctx.type_error(2, "table")),
    };
    let gpu_canvas = {
        let this = borrow_tagged(&cell, "Context")?;
        this.require_live("gpuCanvas").map_err(Error::into_host)?;
        this.gpu_canvas
            .clone()
            .ok_or_else(|| Error::runtime("GPU-canvas context is unavailable").into_host())?
    };
    let (vm, mut loan) = ctx.vm_and_loan();
    let (width, height) = match descriptor {
        Some(descriptor) => {
            let width_val =
                table_get_lent::<_, vm::Value>(&descriptor, vm, reborrow_loan(&mut loan), "width")?;
            let width = from_vm_arg::<Option<u32>>(vm, width_val)?.unwrap_or(0);
            let height_val = table_get_lent::<_, vm::Value>(
                &descriptor,
                vm,
                reborrow_loan(&mut loan),
                "height",
            )?;
            let height = from_vm_arg::<Option<u32>>(vm, height_val)?.unwrap_or(0);
            (width, height)
        }
        None => (0, 0),
    };
    let canvas = with_lent_lua_result(vm, |lua| {
        Ok(gpu_canvas
            .canvas_userdata_with_size(lua, width, height)?
            .raw()
            .clone())
    })?;
    ctx.push(canvas)?;
    Ok(1)
}

fn context_pixel_ratio(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    borrow_tagged(&cell, "Context")?
        .require_live("pixelRatio")
        .map_err(Error::into_host)?;
    let ratio = super::script_pixel_ratio_vm(ctx);
    ctx.push(f64::from(ratio))?;
    Ok(1)
}

fn context_gpu_target(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    borrow_tagged(&cell, "Context")?
        .require_live("gpuTarget")
        .map_err(Error::into_host)?;
    let target = with_lent_lua_result(ctx, |lua| {
        Ok(crate::gpu_canvas::ore::target_userdata(lua)?
            .map(|ud| vm::Value::UserData(ud.raw().clone()))
            .unwrap_or(vm::Value::Nil))
    })?;
    ctx.push(target)?;
    Ok(1)
}

fn context_features(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    borrow_tagged(&cell, "Context")?
        .require_live("features")
        .map_err(Error::into_host)?;
    let bindings =
        crate::luau::facade_app_data::<super::lua_renderer_library::RendererBindings>(ctx)
            .unwrap_or_default();
    let table = with_lent_lua_result(ctx, |lua| Ok(bindings.gpu_features(lua)?.raw()?.clone()))?;
    ctx.push(table)?;
    Ok(1)
}

fn context_shader(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    let name = get_string_arg(ctx, 2)?;
    let gpu_canvas = {
        let this = borrow_tagged(&cell, "Context")?;
        this.require_live("shader").map_err(Error::into_host)?;
        this.gpu_canvas
            .clone()
            .ok_or_else(|| Error::runtime("GPU-canvas context is unavailable").into_host())?
    };
    let values = with_lent_lua_result(ctx, |lua| {
        let results = gpu_canvas.shader_userdata(lua, name)?;
        let mut out = Vec::with_capacity(results.len());
        for value in results {
            out.push(lua.to_vm_value(&value)?);
        }
        Ok(out)
    })?;
    let count = values.len();
    for value in values {
        ctx.push(value)?;
    }
    Ok(count)
}

fn context_emit(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    let name = get_string_arg(ctx, 2)?;
    if name.is_empty() {
        return Err(Error::runtime("Context:emit() event name cannot be empty").into_host());
    }
    let payload = if ctx.top() < 3 {
        ScriptValue::Nil
    } else {
        match ctx.value(3)? {
            vm::Value::Nil => ScriptValue::Nil,
            vm::Value::Number(n) => {
                if !n.is_finite() {
                    return Err(
                        Error::runtime("Context:emit() numeric payload must be finite").into_host(),
                    );
                }
                ScriptValue::Number(n)
            }
            vm::Value::Boolean(b) => ScriptValue::Bool(b),
            val @ vm::Value::String(_) => {
                let s = from_vm_arg::<String>(ctx, val)?;
                ScriptValue::String(s)
            }
            _ => {
                return Err(Error::runtime(
                    "Context:emit() payload must be nil, number, boolean, or string",
                )
                .into_host());
            }
        }
    };
    let emitted = {
        let this = borrow_tagged(&cell, "Context")?;
        this.require_live("emit").map_err(Error::into_host)?;
        Rc::clone(&this.emitted_events)
    };
    let mut queue = crate::SafeRefCell::safe_borrow_mut(&*emitted).map_err(Error::into_host)?;
    let payload_bytes = match &payload {
        ScriptValue::String(s) => s.len(),
        _ => 0,
    };
    let current_bytes: usize = queue
        .iter()
        .map(|(n, v)| {
            n.len().saturating_add(match v {
                ScriptValue::String(s) => s.len(),
                _ => 0,
            })
        })
        .sum();
    if queue.len() >= MAX_CONTEXT_EMITTED_EVENTS
        || current_bytes
            .saturating_add(name.len())
            .saturating_add(payload_bytes)
            > MAX_CONTEXT_EMITTED_EVENT_BYTES
    {
        return Err(Error::runtime("Context:emit() event queue limit exceeded").into_host());
    }
    queue.push((name, payload));
    Ok(0)
}

fn context_set_cursor(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    let cursor = if ctx.top() < 2 {
        None
    } else {
        get_optional_string_arg(ctx, 2)?.filter(|s| !s.is_empty() && s != "auto")
    };
    let pending = {
        let this = borrow_tagged(&cell, "Context")?;
        this.require_live("setCursor").map_err(Error::into_host)?;
        Rc::clone(&this.pending_cursor)
    };
    *crate::SafeRefCell::safe_borrow_mut(&*pending).map_err(Error::into_host)? = Some(cursor);
    Ok(0)
}

fn context_size(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    let (w, h) = {
        let this = borrow_tagged(&cell, "Context")?;
        this.require_live("size").map_err(Error::into_host)?;
        this.logical_size.get()
    };
    ctx.push(f64::from(w))?;
    ctx.push(f64::from(h))?;
    Ok(2)
}

pub(super) fn create_scripted_view_model(_lua: &Lua, _model: ScriptViewModel) -> Result<Table> {
    Err(Error::runtime(
        "ViewModel scripting is retired in nux-engine",
    ))
}

pub(super) fn model_from_table(_table: &Table) -> Result<ScriptViewModel> {
    Err(Error::runtime(
        "ViewModel scripting is retired in nux-engine",
    ))
}

pub(super) fn install_property_binding_support(_lua: &Lua) -> Result<()> {
    Ok(())
}

pub(super) fn install_data_global(
    _lua: &Lua,
    _models: &BTreeMap<String, ScriptViewModel>,
) -> Result<()> {
    Ok(())
}
