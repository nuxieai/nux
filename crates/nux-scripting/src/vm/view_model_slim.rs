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
use nux_runtime::{
    MAX_SCRIPT_HAPTIC_AT_MS, MAX_SCRIPT_HAPTIC_DURATION_MS, MAX_SCRIPT_HAPTIC_PULSES_PER_CALL,
    MIN_SCRIPT_HAPTIC_DURATION_MS, ScriptHapticPulse, ScriptHapticRequest, ScriptValue,
    ScriptViewModel, ScriptedContextSource, canonical_script_haptic_preset,
    push_coalesced_script_haptic,
};

use super::userdata_tags::{
    self, HostFn, borrow_tagged, check_tagged_userdata, dispatch_namecall, from_vm_arg,
    get_optional_string_arg, get_string_arg, install_method_table_tag, runtime_host_err,
    table_get_lent,
};

const MAX_CONTEXT_EMITTED_EVENTS: usize = 256;
const MAX_CONTEXT_EMITTED_EVENT_BYTES: usize = 64 * 1024;

const CONTEXT_METHODS: &[(&str, HostFn)] = &[
    ("viewModel", context_view_model),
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
    ("haptic", context_haptic),
    ("stopHaptics", context_stop_haptics),
];

struct ContextTagInstalled;

fn ensure_context_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<ContextTagInstalled>().is_some() {
        return Ok(());
    }
    install_method_table_tag(
        vm,
        userdata_tags::CONTEXT,
        CONTEXT_METHODS,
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
    pending_haptics: Rc<RefCell<Vec<ScriptHapticRequest>>>,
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
            pending_haptics: Rc::new(RefCell::new(Vec::new())),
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

    pub(super) fn pending_haptics(&self) -> Rc<RefCell<Vec<ScriptHapticRequest>>> {
        Rc::clone(&self.pending_haptics)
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

    #[inline(never)]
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

#[inline(never)]
fn check_context(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedContext>>, HostError> {
    check_tagged_userdata::<ScriptedContext>(ctx, 1, userdata_tags::CONTEXT, "Context")
}

#[inline(never)]
fn check_live_context(
    ctx: &mut HostCtx<'_>,
    method: &'static str,
) -> std::result::Result<Rc<RefCell<ScriptedContext>>, HostError> {
    let cell = check_context(ctx)?;
    borrow_tagged(&cell, "Context")?
        .require_live(method)
        .map_err(Error::into_host)?;
    Ok(cell)
}

#[inline(never)]
fn context_nil_live(
    ctx: &mut HostCtx<'_>,
    method: &'static str,
) -> std::result::Result<usize, HostError> {
    let _ = check_live_context(ctx, method)?;
    ctx.push(vm::Value::Nil)?;
    Ok(1)
}

#[inline(never)]
fn parse_canvas_descriptor(ctx: &mut HostCtx<'_>) -> std::result::Result<Option<vm::Table>, HostError> {
    match ctx.value(2)? {
        vm::Value::Nil => Ok(None),
        vm::Value::Table(table) => Ok(Some(table)),
        _ => Err(ctx.type_error(2, "table")),
    }
}

#[inline(never)]
fn read_canvas_size_lent(
    descriptor: Option<vm::Table>,
    vm: &mut vm::Vm,
    mut loan: crate::luau::Loan<'_>,
) -> std::result::Result<(u32, u32), HostError> {
    match descriptor {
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
            Ok((width, height))
        }
        None => Ok((0, 0)),
    }
}

fn context_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    dispatch_namecall(ctx, "Context", CONTEXT_METHODS)
}

fn context_view_model(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    context_nil_live(ctx, "viewModel")
}

fn context_root_view_model(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    context_nil_live(ctx, "rootViewModel")
}

fn context_data_context(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    context_nil_live(ctx, "dataContext")
}

fn context_mark_needs_update(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_live_context(ctx, "markNeedsUpdate")?;
    borrow_tagged(&cell, "Context")?
        .mark_needs_update_requested
        .set(true);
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
    let descriptor = parse_canvas_descriptor(ctx)?;
    borrow_tagged(&cell, "Context")?
        .require_live("canvas")
        .map_err(Error::into_host)?;
    let (vm, loan) = ctx.vm_and_loan();
    let bindings =
        crate::luau::facade_app_data::<super::lua_renderer_library::RendererBindings>(vm)
            .ok_or_else(|| {
                runtime_host_err(
                    "context:canvas() requires a RenderContext — call setRenderContext() first",
                )
            })?;
    let (width, height) = read_canvas_size_lent(descriptor, vm, loan)?;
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
    let descriptor = parse_canvas_descriptor(ctx)?;
    let gpu_canvas = {
        let this = borrow_tagged(&cell, "Context")?;
        this.require_live("gpuCanvas").map_err(Error::into_host)?;
        this.gpu_canvas
            .clone()
            .ok_or_else(|| runtime_host_err("GPU-canvas context is unavailable"))?
    };
    let (vm, loan) = ctx.vm_and_loan();
    let (width, height) = read_canvas_size_lent(descriptor, vm, loan)?;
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
    let _ = check_live_context(ctx, "pixelRatio")?;
    let ratio = super::script_pixel_ratio_vm(ctx);
    ctx.push(f64::from(ratio))?;
    Ok(1)
}

fn context_gpu_target(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let _ = check_live_context(ctx, "gpuTarget")?;
    let target = with_lent_lua_result(ctx, |lua| {
        Ok(crate::gpu_canvas::ore::target_userdata(lua)?
            .map(|ud| vm::Value::UserData(ud.raw().clone()))
            .unwrap_or(vm::Value::Nil))
    })?;
    ctx.push(target)?;
    Ok(1)
}

fn context_features(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let _ = check_live_context(ctx, "features")?;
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

#[inline(never)]
fn parse_context_pulse_fields(
    at_val: vm::Value,
    dur_val: vm::Value,
    int_val: vm::Value,
) -> std::result::Result<Option<ScriptHapticPulse>, HostError> {
    let at_f64 = match at_val {
        vm::Value::Nil => 0.0,
        vm::Value::Number(n) => n,
        vm::Value::Integer(i) => i as f64,
        _ => return Err(runtime_host_err("Context:haptic() pulse 'at' must be a number")),
    };
    let dur_f64 = match dur_val {
        vm::Value::Number(n) => n,
        vm::Value::Integer(i) => i as f64,
        _ => {
            return Err(runtime_host_err(
                "Context:haptic() pulse 'duration' must be a number",
            ));
        }
    };
    let int_f64 = match int_val {
        vm::Value::Nil => 0.5,
        vm::Value::Number(n) => n,
        vm::Value::Integer(i) => i as f64,
        _ => {
            return Err(runtime_host_err(
                "Context:haptic() pulse 'intensity' must be a number",
            ));
        }
    };
    if !at_f64.is_finite()
        || !dur_f64.is_finite()
        || dur_f64 <= 0.0
        || !int_f64.is_finite()
        || int_f64 <= 0.0
    {
        return Ok(None);
    }
    let at_ms = at_f64.clamp(0.0, f64::from(MAX_SCRIPT_HAPTIC_AT_MS)) as f32;
    let duration_ms = dur_f64
        .clamp(
            f64::from(MIN_SCRIPT_HAPTIC_DURATION_MS),
            f64::from(MAX_SCRIPT_HAPTIC_DURATION_MS),
        )
        .round() as u32;
    let intensity = (int_f64 as f32).clamp(0.0, 1.0);
    if !intensity.is_finite() || intensity <= 0.0 {
        return Ok(None);
    }
    Ok(Some(ScriptHapticPulse {
        at_ms,
        duration_ms,
        intensity,
    }))
}

#[inline(never)]
fn read_pulse_table_lent(
    table: &vm::Table,
    vm: &mut vm::Vm,
    mut loan: crate::luau::Loan<'_>,
) -> std::result::Result<(vm::Value, vm::Value, vm::Value), HostError> {
    let at_val: vm::Value = table_get_lent(table, vm, reborrow_loan(&mut loan), "at")?;
    let dur_val: vm::Value = table_get_lent(table, vm, reborrow_loan(&mut loan), "duration")?;
    let int_val: vm::Value = table_get_lent(table, vm, reborrow_loan(&mut loan), "intensity")?;
    Ok((at_val, dur_val, int_val))
}

#[cold]
#[inline(never)]
fn haptic_max_pulses_err() -> HostError {
    Error::runtime(format!(
        "Context:haptic() accepts at most {MAX_SCRIPT_HAPTIC_PULSES_PER_CALL} pulses per call"
    ))
    .into_host()
}

fn context_haptic(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    // Validate liveness and release the `ScriptedContext` borrow BEFORE reading
    // Lua table arguments so any `__index` metamethod re-entering `context` cannot
    // trip a RefCell borrow violation.
    let pending = {
        let this = borrow_tagged(&cell, "Context")?;
        this.require_live("haptic").map_err(Error::into_host)?;
        Rc::clone(&this.pending_haptics)
    };
    if ctx.top() < 2 {
        return Err(runtime_host_err(
            "Context:haptic() expected preset string or pulse table",
        ));
    }
    let arg1 = ctx.value(2)?;
    let arg2 = if ctx.top() >= 3 {
        Some(ctx.value(3)?)
    } else {
        None
    };

    let req = match arg1 {
        vm::Value::String(preset_str) => {
            let preset_name = preset_str
                .to_str(ctx)
                .map_err(|e| userdata_tags::raise_vm_error(ctx, e))?;
            let intensity_f64 = match arg2 {
                None | Some(vm::Value::Nil) => 1.0,
                Some(vm::Value::Number(n)) => n,
                Some(vm::Value::Integer(i)) => i as f64,
                Some(_) => {
                    return Err(runtime_host_err(
                        "Context:haptic() intensity must be a number",
                    ));
                }
            };
            match canonical_script_haptic_preset(&preset_name) {
                Some(preset) if intensity_f64.is_finite() && intensity_f64 > 0.0 => {
                    let intensity = (intensity_f64 as f32).clamp(0.0, 1.0);
                    if intensity.is_finite() && intensity > 0.0 {
                        Some(ScriptHapticRequest::Preset { preset, intensity })
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }
        vm::Value::Table(table) => {
            let (vm, mut loan) = ctx.vm_and_loan();
            let first_elem: vm::Value =
                table_get_lent(&table, vm, reborrow_loan(&mut loan), 1i64)?;
            if !first_elem.is_nil() {
                if table
                    .raw_len(vm)
                    .map_err(|e| userdata_tags::raise_vm_error(vm, e))?
                    > MAX_SCRIPT_HAPTIC_PULSES_PER_CALL
                {
                    return Err(haptic_max_pulses_err());
                }
                let mut pulses = Vec::new();
                let mut idx: i64 = 1;
                let mut cur = first_elem;
                while !cur.is_nil() {
                    if (idx as usize) > MAX_SCRIPT_HAPTIC_PULSES_PER_CALL {
                        return Err(haptic_max_pulses_err());
                    }
                    let vm::Value::Table(pulse_tbl) = cur else {
                        return Err(Error::runtime(format!(
                            "Context:haptic() pulse entry at index {idx} must be a table"
                        ))
                        .into_host());
                    };
                    let (at_val, dur_val, int_val) =
                        read_pulse_table_lent(&pulse_tbl, vm, reborrow_loan(&mut loan))?;
                    if let Some(pulse) = parse_context_pulse_fields(at_val, dur_val, int_val)? {
                        pulses.push(pulse);
                    }
                    idx = idx.saturating_add(1);
                    cur = table_get_lent(&table, vm, reborrow_loan(&mut loan), idx)?;
                }
                if pulses.is_empty() {
                    None
                } else {
                    Some(ScriptHapticRequest::Pulses(pulses))
                }
            } else {
                let (at_val, dur_val, int_val) =
                    read_pulse_table_lent(&table, vm, reborrow_loan(&mut loan))?;
                if at_val.is_nil() && dur_val.is_nil() && int_val.is_nil() {
                    None
                } else {
                    parse_context_pulse_fields(at_val, dur_val, int_val)?
                        .map(|pulse| ScriptHapticRequest::Pulses(vec![pulse]))
                }
            }
        }
        _ => {
            return Err(runtime_host_err(
                "Context:haptic() expected preset string or pulse table",
            ));
        }
    };

    // Re-check liveness after Lua table reads (which may invoke `__index` metamethods).
    borrow_tagged(&cell, "Context")?
        .require_live("haptic")
        .map_err(Error::into_host)?;
    if let Some(req) = req {
        let mut queue = crate::SafeRefCell::safe_borrow_mut(&*pending).map_err(Error::into_host)?;
        push_coalesced_script_haptic(&mut queue, req);
    }
    Ok(0)
}

fn context_stop_haptics(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_context(ctx)?;
    let pending = {
        let this = borrow_tagged(&cell, "Context")?;
        this.require_live("stopHaptics").map_err(Error::into_host)?;
        Rc::clone(&this.pending_haptics)
    };
    let mut queue = crate::SafeRefCell::safe_borrow_mut(&*pending).map_err(Error::into_host)?;
    push_coalesced_script_haptic(&mut queue, ScriptHapticRequest::Stop);
    Ok(0)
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
