// Translated from:
// /Users/levi/dev/oss/rive-runtime/src/lua/renderer/lua_paint.cpp
// Installed directly on `nuxie_luau_vm`'s tagged plain userdata + direct-field
// `GETTABLEKS` getters + `HostCtx` functions (modeled on `lua_mat2d.rs`).
use std::{cell::RefCell, rc::Rc};

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{AnyUserData, Error, Lua, Result};
use nuxie_render_api::{
    BlendMode, ColorInt, Factory as RenderFactory, Mat2D, RenderPaint as RenderPaintTrait,
    RenderPaintStyle, StrokeCap, StrokeJoin,
};
use nuxie_runtime::ScriptPaint as RuntimeScriptPaint;

use super::lua_mat2d::{ScriptedMat2D, ensure_mat2d_tag, push_mat2d};
use super::lua_renderer_library::RendererBindings;
use super::non_finite::{non_finite_matrix, report_non_finite_vm};
use super::renderer::{ScriptedGradient, ensure_gradient_tag, push_gradient};

const PAINT_USERDATA_TAG: u8 = 14 + 64;
const PAINT_DATA_USERDATA_TAG: u8 = 14 + 65;
const PAINT_METHODS_KEY: &str = "nuxie.paint.methods";

type HostFn = fn(&mut HostCtx<'_>) -> std::result::Result<usize, HostError>;

struct PaintTagInstalled;
struct PaintDataTagInstalled;

fn ensure_paint_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<PaintTagInstalled>().is_some() {
        return Ok(());
    }
    ensure_mat2d_tag(vm)?;
    ensure_gradient_tag(vm)?;

    let methods = vm.create_table()?;
    let copy_fn = vm.create_host_function("copy", paint_copy)?;
    methods.set(vm, "copy", copy_fn)?;
    methods.set_readonly(vm, true)?;
    vm.set_named_registry_value(PAINT_METHODS_KEY, &methods)?;

    let metatable = vm.create_table()?;
    for (name, function) in [
        ("__index", paint_index as HostFn),
        ("__newindex", paint_newindex),
        ("__namecall", paint_namecall),
    ] {
        let f = vm.create_host_function(name, function)?;
        metatable.set(vm, name, f)?;
    }
    metatable.set_readonly(vm, true)?;
    vm.set_tag_metatable(PAINT_USERDATA_TAG, Some(&metatable))?;
    vm.register_direct_fields::<ScriptedPaint>(
        PAINT_USERDATA_TAG,
        &[
            ("thickness", |p| f64::from(p.thickness)),
            ("feather", |p| f64::from(p.feather)),
            ("color", |p| f64::from(p.color)),
        ],
    )?;
    vm.set_app_data(PaintTagInstalled);
    Ok(())
}

fn ensure_paint_data_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<PaintDataTagInstalled>().is_some() {
        return Ok(());
    }
    ensure_mat2d_tag(vm)?;

    let metatable = vm.create_table()?;
    let index_fn = vm.create_host_function("__index", paint_data_index)?;
    metatable.set(vm, "__index", index_fn)?;
    metatable.set_readonly(vm, true)?;
    vm.set_tag_metatable(PAINT_DATA_USERDATA_TAG, Some(&metatable))?;
    vm.register_direct_fields::<ScriptedPaintData>(
        PAINT_DATA_USERDATA_TAG,
        &[
            ("thickness", |p| f64::from(p.0.thickness)),
            ("feather", |p| f64::from(p.0.feather)),
            ("color", |p| f64::from(p.0.color)),
        ],
    )?;
    vm.set_app_data(PaintDataTagInstalled);
    Ok(())
}

pub(super) fn create_scripted_paint_data(
    lua: &Lua,
    paint: RuntimeScriptPaint,
) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_paint_data_tag(vm).map_err(Error::from))?;
    lua.create_tagged_userdata(ScriptedPaintData(paint), PAINT_DATA_USERDATA_TAG)
}

impl RendererBindings {
    pub(super) fn install_paint_global(&self, lua: &Lua) -> Result<()> {
        let bindings = self.clone();
        lua.with_vm(|vm| {
            let install = || -> std::result::Result<(), vm::Error> {
                ensure_paint_tag(vm)?;
                vm.set_app_data(bindings);

                let table = vm.create_table()?;
                for (name, function) in [("new", paint_new as HostFn), ("with", paint_with)] {
                    let f = vm.create_host_function(name, function)?;
                    table.set(vm, name, f)?;
                }
                table.set_readonly(vm, true)?;
                let globals = vm.globals()?;
                globals.set(vm, "Paint", table)
            };
            install().map_err(Error::from)
        })
    }
}

pub(super) struct ScriptedPaintData(pub(super) RuntimeScriptPaint);

fn paint_data_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let Some(cell) = ctx.to_userdata_tagged::<ScriptedPaintData>(1, PAINT_DATA_USERDATA_TAG) else {
        return Err(ctx.type_error(1, "PaintData"));
    };
    let key = ctx.value(2)?;
    let vm::Value::String(s) = key else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    let bytes = s.as_bytes(ctx)?;
    match bytes.as_slice() {
        b"style" => {
            let style = cell
                .try_borrow()
                .map_err(|_| HostError::new("PaintData is in use"))?
                .0
                .style;
            ctx.push(style_name(style))?;
        }
        b"join" => {
            let join = cell
                .try_borrow()
                .map_err(|_| HostError::new("PaintData is in use"))?
                .0
                .join;
            ctx.push(join_name(join))?;
        }
        b"cap" => {
            let cap = cell
                .try_borrow()
                .map_err(|_| HostError::new("PaintData is in use"))?
                .0
                .cap;
            ctx.push(cap_name(cap))?;
        }
        b"thickness" => {
            let thickness = cell
                .try_borrow()
                .map_err(|_| HostError::new("PaintData is in use"))?
                .0
                .thickness;
            ctx.push(f64::from(thickness))?;
        }
        b"blendMode" => {
            let blend_mode = cell
                .try_borrow()
                .map_err(|_| HostError::new("PaintData is in use"))?
                .0
                .blend_mode();
            ctx.push(blend_mode_name(blend_mode))?;
        }
        b"feather" => {
            let feather = cell
                .try_borrow()
                .map_err(|_| HostError::new("PaintData is in use"))?
                .0
                .feather;
            ctx.push(f64::from(feather))?;
        }
        b"color" => {
            let color = cell
                .try_borrow()
                .map_err(|_| HostError::new("PaintData is in use"))?
                .0
                .color;
            ctx.push(f64::from(color))?;
        }
        b"gradientTransform" => push_mat2d(ctx, Mat2D::IDENTITY)?,
        _ => ctx.push(vm::Value::Nil)?,
    }
    Ok(1)
}

/// The gradient a paint draws with, shared with what keeps the paint's
/// render paint (a Text it styles), so the gradient's charge stays for as
/// long as anything draws with its shader.
pub(super) type GradientSlot = Rc<RefCell<Option<ScriptedGradient>>>;

pub(super) struct ScriptedPaint {
    context: RendererBindings,
    pub(super) render_paint: Rc<RefCell<Box<dyn RenderPaintTrait>>>,
    style: RenderPaintStyle,
    color: ColorInt,
    thickness: f32,
    join: StrokeJoin,
    cap: StrokeCap,
    feather: f32,
    blend_mode: BlendMode,
    gradient: GradientSlot,
    gradient_transform: Mat2D,
}

impl ScriptedPaint {
    fn new(factory: &mut dyn RenderFactory) -> Self {
        Self {
            context: RendererBindings::default(),
            render_paint: Rc::new(RefCell::new(factory.make_render_paint())),
            style: RenderPaintStyle::Fill,
            color: 0xff000000,
            thickness: 1.0,
            join: StrokeJoin::Miter,
            cap: StrokeCap::Butt,
            feather: 0.0,
            blend_mode: BlendMode::SrcOver,
            gradient: GradientSlot::default(),
            gradient_transform: Mat2D::IDENTITY,
        }
    }

    fn with_context(mut self, context: RendererBindings) -> Self {
        self.context = context;
        self
    }

    fn copy_from(factory: &mut dyn RenderFactory, source: &Self) -> Self {
        let mut copy = Self::new(factory).with_context(source.context.clone());
        copy.set_style(source.style);
        copy.set_color(source.color);
        copy.set_thickness(source.thickness);
        copy.set_join(source.join);
        copy.set_cap(source.cap);
        copy.set_feather(source.feather);
        copy.set_blend_mode(source.blend_mode);
        if let Ok(gradient) = source.gradient.try_borrow() {
            copy.set_gradient(gradient.clone());
        }
        copy.set_gradient_transform(source.gradient_transform);
        copy
    }

    fn apply_definition_vm(
        &mut self,
        ctx: &mut HostCtx<'_>,
        definition: &vm::Table,
    ) -> std::result::Result<(), HostError> {
        let pairs = definition.pairs::<String, vm::Value>(ctx)?;
        for (key, value) in pairs {
            self.apply_value_vm(ctx, &key, &value)?;
        }
        Ok(())
    }

    fn apply_value_vm(
        &mut self,
        ctx: &mut HostCtx<'_>,
        key: &str,
        value: &vm::Value,
    ) -> std::result::Result<(), HostError> {
        match key {
            "style" => self.set_style(parse_style_vm(ctx, value)?),
            "join" => self.set_join(parse_join_vm(ctx, value)?),
            "cap" => self.set_cap(parse_cap_vm(ctx, value)?),
            "thickness" => {
                self.set_finite_thickness_vm(ctx, number_value_vm(value, "thickness")?)?
            }
            "blendMode" => self.set_blend_mode(parse_blend_mode_vm(ctx, value)?),
            "feather" => self.set_finite_feather_vm(ctx, number_value_vm(value, "feather")?)?,
            "gradient" => self.set_gradient_value_vm(ctx, value)?,
            "gradientTransform" => self.set_gradient_transform_value_vm(ctx, value)?,
            "color" => self.set_color(color_value_vm(value)?),
            _ => {}
        }
        Ok(())
    }

    fn set_style(&mut self, style: RenderPaintStyle) {
        self.style = style;
        if let Ok(mut paint) = self.render_paint.try_borrow_mut() {
            paint.style(style);
        }
    }

    fn set_color(&mut self, color: ColorInt) {
        self.color = color;
        if let Ok(mut paint) = self.render_paint.try_borrow_mut() {
            paint.color(color);
        }
    }

    fn set_thickness(&mut self, thickness: f32) {
        self.thickness = thickness;
        if let Ok(mut paint) = self.render_paint.try_borrow_mut() {
            paint.thickness(thickness);
        }
    }

    /// Sets a thickness from a script. A number that is not finite is
    /// reported and left out, so the paint keeps drawing with its last one.
    fn set_finite_thickness_vm(
        &mut self,
        vm: &mut vm::Vm,
        thickness: f32,
    ) -> std::result::Result<(), HostError> {
        if thickness.is_finite() {
            self.set_thickness(thickness);
            Ok(())
        } else {
            report_non_finite_vm(
                vm,
                "paint.thickness",
                "was ignored",
                &format!("{thickness}"),
            )
        }
    }

    /// Sets a feather from a script, as `set_finite_thickness_vm` does.
    fn set_finite_feather_vm(
        &mut self,
        vm: &mut vm::Vm,
        feather: f32,
    ) -> std::result::Result<(), HostError> {
        if feather.is_finite() {
            self.set_feather(feather);
            Ok(())
        } else {
            report_non_finite_vm(vm, "paint.feather", "was ignored", &format!("{feather}"))
        }
    }

    fn set_join(&mut self, join: StrokeJoin) {
        self.join = join;
        if let Ok(mut paint) = self.render_paint.try_borrow_mut() {
            paint.join(join);
        }
    }

    fn set_cap(&mut self, cap: StrokeCap) {
        self.cap = cap;
        if let Ok(mut paint) = self.render_paint.try_borrow_mut() {
            paint.cap(cap);
        }
    }

    fn set_feather(&mut self, feather: f32) {
        self.feather = feather;
        if let Ok(mut paint) = self.render_paint.try_borrow_mut() {
            paint.feather(feather);
        }
    }

    fn set_blend_mode(&mut self, blend_mode: BlendMode) {
        self.blend_mode = blend_mode;
        if let Ok(mut paint) = self.render_paint.try_borrow_mut() {
            paint.blend_mode(blend_mode);
            paint.additiveness(
                nuxie_runtime::source::shapes::paint::blend_mode::additiveness_for(blend_mode, 255),
            );
        }
    }

    /// Sets the gradient; the gradient's slot keeps its charge for as long
    /// as the render paint draws with its shader.
    fn set_gradient(&mut self, gradient: Option<ScriptedGradient>) {
        if let Ok(mut slot) = self.gradient.try_borrow_mut() {
            *slot = gradient;
            if let Ok(mut paint) = self.render_paint.try_borrow_mut() {
                paint.shader(slot.as_ref().map(|gradient| &*gradient.shader));
            }
        }
    }

    fn set_gradient_value_vm(
        &mut self,
        vm: &vm::Vm,
        value: &vm::Value,
    ) -> std::result::Result<(), HostError> {
        let resolved = extract_gradient_vm(vm, value)?;
        self.set_gradient(resolved);
        Ok(())
    }

    fn set_gradient_transform(&mut self, transform: Mat2D) {
        self.gradient_transform = transform;
        if let Ok(mut paint) = self.render_paint.try_borrow_mut() {
            paint.shader_transform(transform);
        }
    }

    fn set_gradient_transform_value_vm(
        &mut self,
        vm: &mut vm::Vm,
        value: &vm::Value,
    ) -> std::result::Result<(), HostError> {
        let transform = extract_mat2d_vm(vm, value)?;
        if let Some(values) = non_finite_matrix(&transform) {
            report_non_finite_vm(
                vm,
                "paint.gradientTransform",
                "was ignored",
                &format!("the matrix {values}"),
            )?;
            return Ok(());
        }
        self.set_gradient_transform(transform);
        Ok(())
    }
}

fn check_paint(
    ctx: &mut HostCtx<'_>,
    n: usize,
) -> std::result::Result<Rc<RefCell<ScriptedPaint>>, HostError> {
    match ctx.to_userdata_tagged::<ScriptedPaint>(n, PAINT_USERDATA_TAG) {
        Some(cell) => Ok(cell),
        None => Err(ctx.type_error(n, "Paint")),
    }
}

fn extract_gradient_vm(
    vm: &vm::Vm,
    value: &vm::Value,
) -> std::result::Result<Option<ScriptedGradient>, HostError> {
    if let vm::Value::UserData(ud) = value
        && let Ok(cell) = ud.cell::<ScriptedGradient>(vm)
    {
        let gradient = cell
            .try_borrow()
            .map_err(|_| HostError::new("Gradient is in use"))?
            .clone();
        return Ok(Some(gradient));
    }
    Ok(None)
}

fn extract_mat2d_vm(vm: &vm::Vm, value: &vm::Value) -> std::result::Result<Mat2D, HostError> {
    if let vm::Value::UserData(ud) = value
        && let Ok(cell) = ud.cell::<ScriptedMat2D>(vm)
    {
        let matrix = cell
            .try_borrow()
            .map_err(|_| HostError::new("Mat2D is in use"))?
            .0;
        return Ok(matrix);
    }
    Ok(Mat2D::IDENTITY)
}

fn paint_new(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let bindings = ctx
        .app_data::<RendererBindings>()
        .map(|b| (*b).clone())
        .unwrap_or_default();
    let paint = crate::luau::run_in_script_boundary(|| {
        bindings
            .with_factory_borrowed(|factory| Ok(ScriptedPaint::new(factory)))
            .map_err(|e| HostError::raw(e.to_string()))
    })?
    .with_context(bindings);
    let ud = ctx.create_userdata_tagged(paint, PAINT_USERDATA_TAG)?;
    ctx.push(ud)?;
    Ok(1)
}

fn paint_with(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let definition = match ctx.value(1)? {
        vm::Value::Table(table) => table,
        _ => return Err(ctx.type_error(1, "table")),
    };
    let bindings = ctx
        .app_data::<RendererBindings>()
        .map(|b| (*b).clone())
        .unwrap_or_default();
    let mut paint = crate::luau::run_in_script_boundary(|| {
        bindings
            .with_factory_borrowed(|factory| Ok(ScriptedPaint::new(factory)))
            .map_err(|e| HostError::raw(e.to_string()))
    })?
    .with_context(bindings);
    paint.apply_definition_vm(ctx, &definition)?;
    let ud = ctx.create_userdata_tagged(paint, PAINT_USERDATA_TAG)?;
    ctx.push(ud)?;
    Ok(1)
}

fn paint_copy(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_paint(ctx, 1)?;
    let definition = if ctx.top() >= 2 {
        match ctx.value(2)? {
            vm::Value::Nil => None,
            vm::Value::Table(table) => Some(table),
            _ => return Err(ctx.type_error(2, "table")),
        }
    } else {
        None
    };
    let mut copy = crate::luau::run_in_script_boundary(|| {
        let this = cell
            .try_borrow()
            .map_err(|_| HostError::new("Paint is in use"))?;
        this.context
            .with_factory_borrowed(|factory| Ok(ScriptedPaint::copy_from(factory, &this)))
            .map_err(|e| HostError::raw(e.to_string()))
    })?;
    if let Some(definition) = definition {
        copy.apply_definition_vm(ctx, &definition)?;
    }
    let ud = ctx.create_userdata_tagged(copy, PAINT_USERDATA_TAG)?;
    ctx.push(ud)?;
    Ok(1)
}

fn paint_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    if method.as_slice() == b"copy" {
        return paint_copy(ctx);
    }
    Err(HostError::new(format!(
        "attempt to call missing method '{}' of Paint",
        String::from_utf8_lossy(&method)
    )))
}

fn paint_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_paint(ctx, 1)?;
    let key = ctx.value(2)?;
    let vm::Value::String(ref s) = key else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    let bytes = s.as_bytes(ctx)?;
    match bytes.as_slice() {
        b"style" => {
            let style = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .style;
            ctx.push(style_name(style))?;
        }
        b"join" => {
            let join = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .join;
            ctx.push(join_name(join))?;
        }
        b"cap" => {
            let cap = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .cap;
            ctx.push(cap_name(cap))?;
        }
        b"thickness" => {
            let thickness = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .thickness;
            ctx.push(f64::from(thickness))?;
        }
        b"blendMode" => {
            let blend_mode = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .blend_mode;
            ctx.push(blend_mode_name(blend_mode))?;
        }
        b"feather" => {
            let feather = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .feather;
            ctx.push(f64::from(feather))?;
        }
        b"color" => {
            let color = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .color;
            ctx.push(f64::from(color))?;
        }
        b"gradient" => {
            let gradient = {
                let this = cell
                    .try_borrow()
                    .map_err(|_| HostError::new("Paint is in use"))?;
                let slot = this
                    .gradient
                    .try_borrow()
                    .map_err(|_| HostError::new("Gradient is in use"))?;
                slot.clone()
            };
            match gradient {
                Some(gradient) => push_gradient(ctx, gradient)?,
                None => ctx.push(vm::Value::Nil)?,
            }
        }
        b"gradientTransform" => {
            let transform = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .gradient_transform;
            push_mat2d(ctx, transform)?;
        }
        b"copy" => {
            if let Ok(vm::Value::Table(methods)) = ctx.named_registry_value(PAINT_METHODS_KEY) {
                let value: vm::Value = methods.raw_get(ctx, key)?;
                ctx.push(value)?;
            } else {
                ctx.push(vm::Value::Nil)?;
            }
        }
        _ => ctx.push(vm::Value::Nil)?,
    }
    Ok(1)
}

fn paint_newindex(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_paint(ctx, 1)?;
    let key = ctx.value(2)?;
    let value = ctx.value(3)?;
    let vm::Value::String(ref s) = key else {
        return Err(HostError::new("unknown Paint field"));
    };
    let bytes = s.as_bytes(ctx)?;
    match bytes.as_slice() {
        b"style" => {
            let style = parse_style_vm(ctx, &value)?;
            cell.try_borrow_mut()
                .map_err(|_| HostError::new("Paint is in use"))?
                .set_style(style);
        }
        b"join" => {
            let join = parse_join_vm(ctx, &value)?;
            cell.try_borrow_mut()
                .map_err(|_| HostError::new("Paint is in use"))?
                .set_join(join);
        }
        b"cap" => {
            let cap = parse_cap_vm(ctx, &value)?;
            cell.try_borrow_mut()
                .map_err(|_| HostError::new("Paint is in use"))?
                .set_cap(cap);
        }
        b"thickness" => {
            let thickness = check_f32_setter_vm(ctx, &value)?;
            if thickness.is_finite() {
                cell.try_borrow_mut()
                    .map_err(|_| HostError::new("Paint is in use"))?
                    .set_thickness(thickness);
            } else {
                report_non_finite_vm(
                    ctx,
                    "paint.thickness",
                    "was ignored",
                    &format!("{thickness}"),
                )?;
            }
        }
        b"blendMode" => {
            let blend_mode = parse_blend_mode_vm(ctx, &value)?;
            cell.try_borrow_mut()
                .map_err(|_| HostError::new("Paint is in use"))?
                .set_blend_mode(blend_mode);
        }
        b"feather" => {
            let feather = check_f32_setter_vm(ctx, &value)?;
            if feather.is_finite() {
                cell.try_borrow_mut()
                    .map_err(|_| HostError::new("Paint is in use"))?
                    .set_feather(feather);
            } else {
                report_non_finite_vm(ctx, "paint.feather", "was ignored", &format!("{feather}"))?;
            }
        }
        b"color" => {
            let color = color_value_vm(&value)?;
            cell.try_borrow_mut()
                .map_err(|_| HostError::new("Paint is in use"))?
                .set_color(color);
        }
        b"gradient" => {
            let gradient = extract_gradient_vm(ctx, &value)?;
            cell.try_borrow_mut()
                .map_err(|_| HostError::new("Paint is in use"))?
                .set_gradient(gradient);
        }
        b"gradientTransform" => {
            let transform = extract_mat2d_vm(ctx, &value)?;
            if let Some(values) = non_finite_matrix(&transform) {
                report_non_finite_vm(
                    ctx,
                    "paint.gradientTransform",
                    "was ignored",
                    &format!("the matrix {values}"),
                )?;
                return Ok(0);
            }
            cell.try_borrow_mut()
                .map_err(|_| HostError::new("Paint is in use"))?
                .set_gradient_transform(transform);
        }
        other => {
            return Err(HostError::new(format!(
                "unknown field '{}'",
                String::from_utf8_lossy(other)
            )));
        }
    }
    Ok(0)
}

fn check_f32_setter_vm(ctx: &vm::Vm, value: &vm::Value) -> std::result::Result<f32, HostError> {
    match value {
        vm::Value::Number(v) => Ok(*v as f32),
        vm::Value::Integer(v) => Ok(*v as f32),
        vm::Value::String(s) => {
            let bytes = s.as_bytes(ctx)?;
            let text = String::from_utf8_lossy(&bytes);
            text.trim()
                .parse::<f64>()
                .map(|v| v as f32)
                .map_err(|_| HostError::raw("error converting Lua string to f32"))
        }
        other => Err(HostError::raw(format!(
            "error converting Lua {} to f32",
            other.type_name()
        ))),
    }
}

fn number_value_vm(value: &vm::Value, name: &str) -> std::result::Result<f32, HostError> {
    match value {
        vm::Value::Integer(value) => Ok(*value as f32),
        vm::Value::Number(value) => Ok(*value as f32),
        _ => Err(HostError::raw(format!("expected numeric {name}"))),
    }
}

fn color_value_vm(value: &vm::Value) -> std::result::Result<ColorInt, HostError> {
    match value {
        vm::Value::Integer(value) => Ok(*value as ColorInt),
        vm::Value::Number(value) => {
            if value.fract() == 0.0
                && value.is_finite()
                && *value >= i64::MIN as f64
                && *value <= i64::MAX as f64
            {
                Ok((*value as i64) as ColorInt)
            } else {
                Ok(*value as ColorInt)
            }
        }
        _ => Err(HostError::raw("expected numeric color")),
    }
}

fn string_value_vm(ctx: &vm::Vm, value: &vm::Value) -> std::result::Result<String, HostError> {
    match value {
        vm::Value::String(s) => {
            let bytes = s.as_bytes(ctx)?;
            String::from_utf8(bytes).map_err(|_| HostError::raw("expected UTF-8 string"))
        }
        _ => Err(HostError::raw("expected string")),
    }
}

fn parse_style_vm(
    ctx: &vm::Vm,
    value: &vm::Value,
) -> std::result::Result<RenderPaintStyle, HostError> {
    match string_value_vm(ctx, value)?.as_str() {
        "stroke" => Ok(RenderPaintStyle::Stroke),
        "fill" => Ok(RenderPaintStyle::Fill),
        other => Err(HostError::raw(format!(
            "'{other}' is not a valid PaintStyle"
        ))),
    }
}

pub(super) fn style_name(style: RenderPaintStyle) -> &'static str {
    match style {
        RenderPaintStyle::Stroke => "stroke",
        RenderPaintStyle::Fill => "fill",
    }
}

fn parse_join_vm(ctx: &vm::Vm, value: &vm::Value) -> std::result::Result<StrokeJoin, HostError> {
    match string_value_vm(ctx, value)?.as_str() {
        "miter" => Ok(StrokeJoin::Miter),
        "round" => Ok(StrokeJoin::Round),
        "bevel" => Ok(StrokeJoin::Bevel),
        other => Err(HostError::raw(format!(
            "'{other}' is not a valid StrokeJoin"
        ))),
    }
}

pub(super) fn join_name(join: StrokeJoin) -> &'static str {
    match join {
        StrokeJoin::Miter => "miter",
        StrokeJoin::Round => "round",
        StrokeJoin::Bevel => "bevel",
    }
}

fn parse_cap_vm(ctx: &vm::Vm, value: &vm::Value) -> std::result::Result<StrokeCap, HostError> {
    match string_value_vm(ctx, value)?.as_str() {
        "butt" => Ok(StrokeCap::Butt),
        "round" => Ok(StrokeCap::Round),
        "square" => Ok(StrokeCap::Square),
        other => Err(HostError::raw(format!(
            "'{other}' is not a valid StrokeCap"
        ))),
    }
}

pub(super) fn cap_name(cap: StrokeCap) -> &'static str {
    match cap {
        StrokeCap::Butt => "butt",
        StrokeCap::Round => "round",
        StrokeCap::Square => "square",
    }
}

fn parse_blend_mode_vm(
    ctx: &vm::Vm,
    value: &vm::Value,
) -> std::result::Result<BlendMode, HostError> {
    parse_blend_mode_name(&string_value_vm(ctx, value)?).map_err(|e| HostError::raw(e.to_string()))
}

pub(super) fn parse_blend_mode_name(value: &str) -> Result<BlendMode> {
    match value {
        "srcOver" => Ok(BlendMode::SrcOver),
        "additive" => Ok(BlendMode::Additive),
        "screen" => Ok(BlendMode::Screen),
        "overlay" => Ok(BlendMode::Overlay),
        "darken" => Ok(BlendMode::Darken),
        "lighten" => Ok(BlendMode::Lighten),
        "colorDodge" => Ok(BlendMode::ColorDodge),
        "colorBurn" => Ok(BlendMode::ColorBurn),
        "hardLight" => Ok(BlendMode::HardLight),
        "softLight" => Ok(BlendMode::SoftLight),
        "difference" => Ok(BlendMode::Difference),
        "exclusion" => Ok(BlendMode::Exclusion),
        "multiply" => Ok(BlendMode::Multiply),
        "hue" => Ok(BlendMode::Hue),
        "saturation" => Ok(BlendMode::Saturation),
        "color" => Ok(BlendMode::Color),
        "luminosity" => Ok(BlendMode::Luminosity),
        other => Err(Error::runtime(format!(
            "'{other}' is not a valid BlendMode"
        ))),
    }
}

pub(super) fn blend_mode_name(blend_mode: BlendMode) -> &'static str {
    match blend_mode {
        BlendMode::SrcOver => "srcOver",
        BlendMode::Additive => "additive",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::ColorDodge => "colorDodge",
        BlendMode::ColorBurn => "colorBurn",
        BlendMode::HardLight => "hardLight",
        BlendMode::SoftLight => "softLight",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Multiply => "multiply",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
    }
}

#[cfg(test)]
mod upstream_blend_mode_tests {
    use super::ScriptedPaint;
    use nuxie_render_api::*;
    use std::any::Any;

    struct RecordingPaint {
        blend: BlendMode,
        additive: f32,
    }

    impl RenderPaint for RecordingPaint {
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn style(&mut self, _: RenderPaintStyle) {}
        fn color(&mut self, _: ColorInt) {}
        fn thickness(&mut self, _: f32) {}
        fn join(&mut self, _: StrokeJoin) {}
        fn cap(&mut self, _: StrokeCap) {}
        fn feather(&mut self, _: f32) {}
        fn additiveness(&mut self, value: f32) {
            self.additive = value;
        }
        fn blend_mode(&mut self, value: BlendMode) {
            self.blend = value;
        }
        fn shader(&mut self, _: Option<&dyn RenderShader>) {}
        fn shader_transform(&mut self, _: Mat2D) {}
        fn invalidate_stroke(&mut self) {}
    }

    struct RecordingFactory(NullFactory);
    impl Factory for RecordingFactory {
        fn make_render_buffer(
            &mut self,
            kind: RenderBufferType,
            flags: RenderBufferFlags,
            size: usize,
        ) -> Box<dyn RenderBuffer> {
            self.0.make_render_buffer(kind, flags, size)
        }
        fn make_linear_gradient(
            &mut self,
            sx: f32,
            sy: f32,
            ex: f32,
            ey: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.0.make_linear_gradient(sx, sy, ex, ey, colors, stops)
        }
        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            radius: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.0.make_radial_gradient(cx, cy, radius, colors, stops)
        }
        fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
            self.0.make_render_path(path, fill)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.0.make_empty_render_path()
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            Box::new(RecordingPaint {
                blend: BlendMode::SrcOver,
                additive: 0.0,
            })
        }
        fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.0.decode_image(data)
        }
    }

    fn recorded(paint: &ScriptedPaint) -> std::cell::Ref<'_, RecordingPaint> {
        std::cell::Ref::map(paint.render_paint.borrow(), |paint| {
            paint
                .as_any()
                .downcast_ref::<RecordingPaint>()
                .expect("recording render paint")
        })
    }

    // tests/unit_tests/runtime/blend_mode_test.cpp at 3d0d3f56.
    #[test]
    fn a_scripted_paint_sets_additiveness_alongside_the_mode() {
        let mut factory = RecordingFactory(NullFactory::new());
        let mut paint = ScriptedPaint::new(&mut factory);
        let _ = recorded(&paint);

        paint.set_blend_mode(BlendMode::Additive);
        assert_eq!(recorded(&paint).blend, BlendMode::Additive);
        assert!((recorded(&paint).additive - 1.0).abs() <= 100.0 * f32::EPSILON);

        paint.set_blend_mode(BlendMode::Multiply);
        assert_eq!(recorded(&paint).blend, BlendMode::Multiply);
        assert_eq!(recorded(&paint).additive, 0.0);

        paint.set_blend_mode(BlendMode::Additive);
        let clone = ScriptedPaint::copy_from(&mut factory, &paint);
        assert_eq!(recorded(&clone).blend, BlendMode::Additive);
        assert!((recorded(&clone).additive - 1.0).abs() <= 100.0 * f32::EPSILON);
    }
}

#[cfg(all(test, feature = "compiler"))]
mod host_ctx_regression_tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::vm::{ScriptVm, ScriptingLogLevel};
    use nuxie_render_api::{NullFactory, PersistentFactory};

    #[test]
    fn signed_packed_colors_are_preserved_across_paint_paths() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(NullFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        let (from_with, from_setter, from_copy, from_unsigned): (u32, u32, u32, u32) = vm
            .eval(
                r#"
                local a = Paint.with({ color = -65536 })
                local b = Paint.new()
                b.color = -65536
                local c = b:copy({ color = -1 })
                local d = Paint.with({ color = 0xff112233 })
                return a.color, b.color, c.color, d.color
                "#,
            )
            .unwrap();

        assert_eq!(from_with, 0xffff_0000);
        assert_eq!(from_setter, 0xffff_0000);
        assert_eq!(from_copy, 0xffff_ffff);
        assert_eq!(from_unsigned, 0xff11_2233);
    }

    #[test]
    fn paint_factory_borrow_conflict_stays_inside_script_error_boundary() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(NullFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        vm.eval::<()>("existing_paint = Paint.new()").unwrap();
        {
            let _held = factory.borrow_mut();
            let (ok_new, ok_with, ok_copy): (bool, bool, bool) = vm
                .eval(
                    r#"
                    local ok1 = pcall(Paint.new)
                    local ok2 = pcall(Paint.with, { thickness = 2 })
                    local ok3 = pcall(function() return existing_paint:copy() end)
                    return ok1, ok2, ok3
                    "#,
                )
                .unwrap();
            assert!(!ok_new, "Paint.new must fail while factory is borrowed");
            assert!(!ok_with, "Paint.with must fail while factory is borrowed");
            assert!(!ok_copy, "paint:copy must fail while factory is borrowed");
        }

        // Interpreter state remains intact after the borrow conflict clears.
        let thickness: f32 = vm
            .eval("local p = Paint.with({ thickness = 7 }); return p.thickness")
            .unwrap();
        assert_eq!(thickness, 7.0);
    }

    #[test]
    fn non_finite_warning_sink_can_inspect_lua_vm_on_paint_and_gradient() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(NullFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        vm.lua().globals().set("ctx_tag", "frame-42").unwrap();

        let observed: Rc<RefCell<Vec<(ScriptingLogLevel, Result<String, String>, String)>>> =
            Rc::new(RefCell::new(Vec::new()));
        let observed_sink = Rc::clone(&observed);
        let lua_for_sink = vm.lua().clone();
        vm.set_log_sink(move |level, bytes| {
            let tag = lua_for_sink
                .globals()
                .get::<String>("ctx_tag")
                .map_err(|e| e.to_string());
            observed_sink.borrow_mut().push((
                level,
                tag,
                String::from_utf8_lossy(bytes).into_owned(),
            ));
        });

        vm.eval::<()>(
            r#"
            local nan = 0 / 0
            local p = Paint.new()
            p.thickness = nan
            p.feather = nan
            p.gradientTransform = Mat2D.values(nan, 0, 0, 1, 0, 0)
            local _ = Gradient.linear(Vector.xy(nan, 0), Vector.xy(1, 0), {
                { position = 0, color = 0xff000000 },
                { position = 1, color = 0xffffffff },
            })
            "#,
        )
        .unwrap();

        let warnings = observed.borrow();
        assert_eq!(warnings.len(), 4, "expected 4 warnings, got: {warnings:?}");
        for (level, tag, message) in warnings.iter() {
            assert_eq!(*level, ScriptingLogLevel::Warn);
            assert_eq!(
                tag.as_deref(),
                Ok("frame-42"),
                "warning sink failed to inspect Lua VM on warning: {message}"
            );
        }
    }
}
