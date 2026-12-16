// Translated from:
// /Users/levi/dev/oss/rive-runtime/src/lua/renderer/lua_paint.cpp
// Installed directly on `nux_luau_vm`'s tagged plain userdata + direct-field
// `GETTABLEKS` getters + `HostCtx` functions (modeled on `lua_mat2d.rs`).
use std::{cell::RefCell, rc::Rc};

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{AnyUserData, Error, Lua, Result};
#[cfg(test)]
use nux_render_api::Factory as RenderFactory;
use nux_render_api::{
    BlendMode, ColorInt, Mat2D, RenderPaint as RenderPaintTrait, RenderPaintStyle, StrokeCap,
    StrokeJoin,
};
use nux_runtime::ScriptPaint as RuntimeScriptPaint;

use super::lua_mat2d::{ScriptedMat2D, ensure_mat2d_tag, push_mat2d};
use super::lua_renderer_library::RendererBindings;
use super::non_finite::{non_finite_matrix, report_non_finite_vm};
use super::renderer::{ScriptedGradient, ensure_gradient_tag, push_gradient};

const PAINT_USERDATA_TAG: u8 = super::userdata_tags::PAINT;
const PAINT_DATA_USERDATA_TAG: u8 = super::userdata_tags::PAINT_DATA;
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
    super::userdata_tags::install_builtin_tag_metatable(vm, PAINT_USERDATA_TAG, &metatable)?;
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
    super::userdata_tags::install_builtin_tag_metatable(vm, PAINT_DATA_USERDATA_TAG, &metatable)?;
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

#[allow(dead_code)]
pub(super) fn create_scripted_paint_data(
    lua: &Lua,
    paint: RuntimeScriptPaint,
) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_paint_data_tag(vm).map_err(Error::from))?;
    lua.create_tagged_userdata(ScriptedPaintData(paint), PAINT_DATA_USERDATA_TAG)
}

pub(super) fn create_scripted_paint_data_vm(
    vm: &mut vm::Vm,
    paint: RuntimeScriptPaint,
) -> std::result::Result<vm::AnyUserData, HostError> {
    ensure_paint_data_tag(vm)?;
    super::userdata_tags::create_tagged_userdata_vm(
        vm,
        ScriptedPaintData(paint),
        PAINT_DATA_USERDATA_TAG,
    )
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

#[derive(Clone, Copy)]
enum PaintField {
    Style,
    Join,
    Cap,
    Thickness,
    BlendMode,
    Feather,
    Color,
    Gradient,
    GradientTransform,
    Copy,
}

fn match_paint_field(bytes: &[u8]) -> Option<PaintField> {
    match bytes {
        b"style" => Some(PaintField::Style),
        b"join" => Some(PaintField::Join),
        b"cap" => Some(PaintField::Cap),
        b"thickness" => Some(PaintField::Thickness),
        b"blendMode" => Some(PaintField::BlendMode),
        b"feather" => Some(PaintField::Feather),
        b"color" => Some(PaintField::Color),
        b"gradient" => Some(PaintField::Gradient),
        b"gradientTransform" => Some(PaintField::GradientTransform),
        b"copy" => Some(PaintField::Copy),
        _ => None,
    }
}

fn paint_data_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let Some(cell) = ctx.to_userdata_tagged::<ScriptedPaintData>(1, PAINT_DATA_USERDATA_TAG) else {
        return Err(ctx.type_error(1, "PaintData"));
    };
    let key = ctx.value(2)?;
    let vm::Value::String(s) = key else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    let field = s.with_bytes(ctx, match_paint_field)?;
    match field {
        Some(PaintField::Style) => {
            let style = cell
                .try_borrow()
                .map_err(|_| HostError::new("PaintData is in use"))?
                .0
                .style;
            ctx.push(style_name(style))?;
        }
        Some(PaintField::Join) => {
            let join = cell
                .try_borrow()
                .map_err(|_| HostError::new("PaintData is in use"))?
                .0
                .join;
            ctx.push(join_name(join))?;
        }
        Some(PaintField::Cap) => {
            let cap = cell
                .try_borrow()
                .map_err(|_| HostError::new("PaintData is in use"))?
                .0
                .cap;
            ctx.push(cap_name(cap))?;
        }
        Some(PaintField::Thickness) => {
            let thickness = cell
                .try_borrow()
                .map_err(|_| HostError::new("PaintData is in use"))?
                .0
                .thickness;
            ctx.push(f64::from(thickness))?;
        }
        Some(PaintField::BlendMode) => {
            let blend_mode = cell
                .try_borrow()
                .map_err(|_| HostError::new("PaintData is in use"))?
                .0
                .blend_mode();
            ctx.push(blend_mode_name(blend_mode))?;
        }
        Some(PaintField::Feather) => {
            let feather = cell
                .try_borrow()
                .map_err(|_| HostError::new("PaintData is in use"))?
                .0
                .feather;
            ctx.push(f64::from(feather))?;
        }
        Some(PaintField::Color) => {
            let color = cell
                .try_borrow()
                .map_err(|_| HostError::new("PaintData is in use"))?
                .0
                .color;
            ctx.push(f64::from(color))?;
        }
        Some(PaintField::GradientTransform) => push_mat2d(ctx, Mat2D::IDENTITY)?,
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
    fn from_render_paint(render_paint: Box<dyn RenderPaintTrait>) -> Self {
        Self {
            context: RendererBindings::default(),
            render_paint: Rc::new(RefCell::new(render_paint)),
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

    #[cfg(test)]
    fn new(factory: &mut dyn RenderFactory) -> Self {
        Self::from_render_paint(factory.make_render_paint())
    }

    fn with_context(mut self, context: RendererBindings) -> Self {
        self.context = context;
        self
    }

    fn from_render_paint_and_snapshot(
        render_paint: Box<dyn RenderPaintTrait>,
        snapshot: PaintSnapshot,
    ) -> Self {
        let mut copy = Self::from_render_paint(render_paint).with_context(snapshot.context);
        copy.set_style(snapshot.style);
        copy.set_color(snapshot.color);
        copy.set_thickness(snapshot.thickness);
        copy.set_join(snapshot.join);
        copy.set_cap(snapshot.cap);
        copy.set_feather(snapshot.feather);
        copy.set_blend_mode(snapshot.blend_mode);
        copy.set_gradient(snapshot.gradient);
        copy.set_gradient_transform(snapshot.gradient_transform);
        copy
    }

    #[cfg(test)]
    fn copy_from(factory: &mut dyn RenderFactory, source: &Self) -> Self {
        let snapshot = PaintSnapshot::from_paint(source);
        Self::from_render_paint_and_snapshot(factory.make_render_paint(), snapshot)
    }

    fn apply_definition_vm(
        &mut self,
        ctx: &mut HostCtx<'_>,
        definition: &vm::Table,
    ) -> std::result::Result<(), HostError> {
        let pairs = definition.pairs::<vm::Value, vm::Value>(ctx)?;
        for (key, value) in pairs {
            match key {
                vm::Value::String(s) => {
                    let bytes = s.as_bytes(ctx)?;
                    let key_str = String::from_utf8(bytes)
                        .map_err(|_| HostError::raw("error converting Lua string to UTF-8"))?;
                    self.apply_value_vm(ctx, &key_str, &value)?;
                }
                // Match facade `String::from_lua`: numbers coerce to strings and
                // do not match any Paint field name, so ignore them cleanly.
                vm::Value::Integer(_) | vm::Value::Number(_) => {}
                other => {
                    return Err(HostError::raw(format!(
                        "error converting Lua {} to String",
                        other.type_name()
                    )));
                }
            }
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
            "style" => {
                let style = parse_style_vm(ctx, value)?;
                let mut paint = self
                    .render_paint
                    .try_borrow_mut()
                    .map_err(|_| HostError::new("Paint is in use"))?;
                self.style = style;
                crate::luau::with_lent_vm_result(ctx, || {
                    paint.style(style);
                    Ok(())
                })?;
            }
            "join" => {
                let join = parse_join_vm(ctx, value)?;
                let mut paint = self
                    .render_paint
                    .try_borrow_mut()
                    .map_err(|_| HostError::new("Paint is in use"))?;
                self.join = join;
                crate::luau::with_lent_vm_result(ctx, || {
                    paint.join(join);
                    Ok(())
                })?;
            }
            "cap" => {
                let cap = parse_cap_vm(ctx, value)?;
                let mut paint = self
                    .render_paint
                    .try_borrow_mut()
                    .map_err(|_| HostError::new("Paint is in use"))?;
                self.cap = cap;
                crate::luau::with_lent_vm_result(ctx, || {
                    paint.cap(cap);
                    Ok(())
                })?;
            }
            "thickness" => {
                let thickness = number_value_vm(value, "thickness")?;
                if thickness.is_finite() {
                    let mut paint = self
                        .render_paint
                        .try_borrow_mut()
                        .map_err(|_| HostError::new("Paint is in use"))?;
                    self.thickness = thickness;
                    crate::luau::with_lent_vm_result(ctx, || {
                        paint.thickness(thickness);
                        Ok(())
                    })?;
                } else {
                    report_non_finite_vm(
                        ctx,
                        "paint.thickness",
                        "was ignored",
                        &format!("{thickness}"),
                    )?;
                }
            }
            "blendMode" => {
                let blend_mode = parse_blend_mode_vm(ctx, value)?;
                let mut paint = self
                    .render_paint
                    .try_borrow_mut()
                    .map_err(|_| HostError::new("Paint is in use"))?;
                self.blend_mode = blend_mode;
                crate::luau::with_lent_vm_result(ctx, || {
                    paint.blend_mode(blend_mode);
                    paint.additiveness(
                        nux_runtime::source::shapes::paint::blend_mode::additiveness_for(
                            blend_mode, 255,
                        ),
                    );
                    Ok(())
                })?;
            }
            "feather" => {
                let feather = number_value_vm(value, "feather")?;
                if feather.is_finite() {
                    let mut paint = self
                        .render_paint
                        .try_borrow_mut()
                        .map_err(|_| HostError::new("Paint is in use"))?;
                    self.feather = feather;
                    crate::luau::with_lent_vm_result(ctx, || {
                        paint.feather(feather);
                        Ok(())
                    })?;
                } else {
                    report_non_finite_vm(
                        ctx,
                        "paint.feather",
                        "was ignored",
                        &format!("{feather}"),
                    )?;
                }
            }
            "gradient" => {
                let gradient = extract_gradient_vm(ctx, value)?;
                let mut paint = self
                    .render_paint
                    .try_borrow_mut()
                    .map_err(|_| HostError::new("Paint is in use"))?;
                let prev_gradient = {
                    let mut slot = self
                        .gradient
                        .try_borrow_mut()
                        .map_err(|_| HostError::new("Gradient is in use"))?;
                    std::mem::replace(&mut *slot, gradient.clone())
                };
                crate::luau::with_lent_vm_result(ctx, || {
                    paint.shader(gradient.as_ref().map(|g| &*g.shader));
                    drop(prev_gradient);
                    drop(gradient);
                    Ok(())
                })?;
            }
            "gradientTransform" => {
                let transform = extract_mat2d_vm(ctx, value)?;
                if let Some(values) = non_finite_matrix(&transform) {
                    report_non_finite_vm(
                        ctx,
                        "paint.gradientTransform",
                        "was ignored",
                        &format!("the matrix {values}"),
                    )?;
                    return Ok(());
                }
                let mut paint = self
                    .render_paint
                    .try_borrow_mut()
                    .map_err(|_| HostError::new("Paint is in use"))?;
                self.gradient_transform = transform;
                crate::luau::with_lent_vm_result(ctx, || {
                    paint.shader_transform(transform);
                    Ok(())
                })?;
            }
            "color" => {
                let color = color_value_vm(value)?;
                let mut paint = self
                    .render_paint
                    .try_borrow_mut()
                    .map_err(|_| HostError::new("Paint is in use"))?;
                self.color = color;
                crate::luau::with_lent_vm_result(ctx, || {
                    paint.color(color);
                    Ok(())
                })?;
            }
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
                nux_runtime::source::shapes::paint::blend_mode::additiveness_for(blend_mode, 255),
            );
        }
    }

    /// Sets the gradient; the gradient's slot keeps its charge for as long
    /// as the render paint draws with its shader.
    fn set_gradient(&mut self, gradient: Option<ScriptedGradient>) {
        if let Ok(mut slot) = self.gradient.try_borrow_mut() {
            *slot = gradient.clone();
        }
        if let Ok(mut paint) = self.render_paint.try_borrow_mut() {
            paint.shader(gradient.as_ref().map(|gradient| &*gradient.shader));
        }
    }

    fn set_gradient_transform(&mut self, transform: Mat2D) {
        self.gradient_transform = transform;
        if let Ok(mut paint) = self.render_paint.try_borrow_mut() {
            paint.shader_transform(transform);
        }
    }
}

struct PaintSnapshot {
    context: RendererBindings,
    style: RenderPaintStyle,
    color: ColorInt,
    thickness: f32,
    join: StrokeJoin,
    cap: StrokeCap,
    feather: f32,
    blend_mode: BlendMode,
    gradient: Option<ScriptedGradient>,
    gradient_transform: Mat2D,
}

impl PaintSnapshot {
    fn from_paint(source: &ScriptedPaint) -> Self {
        Self {
            context: source.context.clone(),
            style: source.style,
            color: source.color,
            thickness: source.thickness,
            join: source.join,
            cap: source.cap,
            feather: source.feather,
            blend_mode: source.blend_mode,
            gradient: source.gradient.try_borrow().ok().and_then(|g| g.clone()),
            gradient_transform: source.gradient_transform,
        }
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

fn push_scripted_paint(
    ctx: &mut HostCtx<'_>,
    paint: ScriptedPaint,
) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| ctx.push_userdata_tagged(paint, PAINT_USERDATA_TAG))?;
    Ok(1)
}

fn paint_new(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let bindings = crate::luau::facade_app_data::<RendererBindings>(ctx).unwrap_or_default();
    let render_paint = crate::luau::with_lent_vm_result(ctx, || {
        bindings
            .with_factory_borrowed(|factory| Ok(factory.make_render_paint()))
            .map_err(|e| HostError::raw(e.to_string()))
    })?;
    let paint = ScriptedPaint::from_render_paint(render_paint).with_context(bindings);
    push_scripted_paint(ctx, paint)
}

fn drop_paint_in_script_boundary(
    ctx: &mut HostCtx<'_>,
    paint: ScriptedPaint,
) -> std::result::Result<(), HostError> {
    crate::luau::with_lent_vm_result(ctx, move || {
        drop(paint);
        Ok(())
    })
}

fn paint_with(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let definition = match ctx.value(1)? {
        vm::Value::Table(table) => table,
        _ => return Err(ctx.type_error(1, "table")),
    };
    let bindings = crate::luau::facade_app_data::<RendererBindings>(ctx).unwrap_or_default();
    let render_paint = crate::luau::with_lent_vm_result(ctx, || {
        bindings
            .with_factory_borrowed(|factory| Ok(factory.make_render_paint()))
            .map_err(|e| HostError::raw(e.to_string()))
    })?;
    let mut paint = ScriptedPaint::from_render_paint(render_paint).with_context(bindings);
    if let Err(err) = paint.apply_definition_vm(ctx, &definition) {
        drop_paint_in_script_boundary(ctx, paint)?;
        return Err(err);
    }
    push_scripted_paint(ctx, paint)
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
    let snapshot = {
        let this = cell
            .try_borrow()
            .map_err(|_| HostError::new("Paint is in use"))?;
        PaintSnapshot::from_paint(&this)
    };
    let render_paint = crate::luau::with_lent_vm_result(ctx, || {
        snapshot
            .context
            .with_factory_borrowed(|factory| Ok(factory.make_render_paint()))
            .map_err(|e| HostError::raw(e.to_string()))
    })?;
    let mut copy = crate::luau::with_lent_vm_result(ctx, || {
        Ok(ScriptedPaint::from_render_paint_and_snapshot(
            render_paint,
            snapshot,
        ))
    })?;
    if let Some(definition) = definition
        && let Err(err) = copy.apply_definition_vm(ctx, &definition)
    {
        drop_paint_in_script_boundary(ctx, copy)?;
        return Err(err);
    }
    push_scripted_paint(ctx, copy)
}

fn paint_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let is_copy: std::result::Result<(), HostError> =
        ctx.with_namecall_method(|method| match method {
            Some(b"copy") => Ok(()),
            Some(other) => Err(HostError::new(format!(
                "attempt to call missing method '{}' of Paint",
                String::from_utf8_lossy(other)
            ))),
            None => Err(HostError::new("missing method name")),
        });
    is_copy?;
    paint_copy(ctx)
}

fn paint_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_paint(ctx, 1)?;
    let key = ctx.value(2)?;
    let vm::Value::String(ref s) = key else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    let field = s.with_bytes(ctx, match_paint_field)?;
    match field {
        Some(PaintField::Style) => {
            let style = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .style;
            ctx.push(style_name(style))?;
        }
        Some(PaintField::Join) => {
            let join = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .join;
            ctx.push(join_name(join))?;
        }
        Some(PaintField::Cap) => {
            let cap = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .cap;
            ctx.push(cap_name(cap))?;
        }
        Some(PaintField::Thickness) => {
            let thickness = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .thickness;
            ctx.push(f64::from(thickness))?;
        }
        Some(PaintField::BlendMode) => {
            let blend_mode = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .blend_mode;
            ctx.push(blend_mode_name(blend_mode))?;
        }
        Some(PaintField::Feather) => {
            let feather = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .feather;
            ctx.push(f64::from(feather))?;
        }
        Some(PaintField::Color) => {
            let color = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .color;
            ctx.push(f64::from(color))?;
        }
        Some(PaintField::Gradient) => {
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
        Some(PaintField::GradientTransform) => {
            let transform = cell
                .try_borrow()
                .map_err(|_| HostError::new("Paint is in use"))?
                .gradient_transform;
            push_mat2d(ctx, transform)?;
        }
        Some(PaintField::Copy) => {
            if let Ok(vm::Value::Table(methods)) = ctx.named_registry_value(PAINT_METHODS_KEY) {
                let value: vm::Value = methods.raw_get(ctx, key)?;
                ctx.push(value)?;
            } else {
                ctx.push(vm::Value::Nil)?;
            }
        }
        None => ctx.push(vm::Value::Nil)?,
    }
    Ok(1)
}

fn update_paint_field(
    ctx: &mut HostCtx<'_>,
    cell: &Rc<RefCell<ScriptedPaint>>,
    update_cached: impl FnOnce(&mut ScriptedPaint),
    update_backend: impl FnOnce(&mut dyn RenderPaintTrait),
) -> std::result::Result<(), HostError> {
    let render_paint = {
        let this = cell
            .try_borrow()
            .map_err(|_| HostError::new("Paint is in use"))?;
        Rc::clone(&this.render_paint)
    };
    let mut paint = render_paint
        .try_borrow_mut()
        .map_err(|_| HostError::new("Paint is in use"))?;
    {
        let mut this = cell
            .try_borrow_mut()
            .map_err(|_| HostError::new("Paint is in use"))?;
        update_cached(&mut this);
    }
    crate::luau::with_lent_vm_result(ctx, || {
        update_backend(&mut **paint);
        Ok(())
    })
}

fn paint_newindex(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_paint(ctx, 1)?;
    let key = ctx.value(2)?;
    let value = ctx.value(3)?;
    let vm::Value::String(ref s) = key else {
        return Err(HostError::new("unknown Paint field"));
    };
    let field: std::result::Result<PaintField, HostError> = s.with_bytes(ctx, |bytes| {
        match_paint_field(bytes)
            .filter(|field| !matches!(field, PaintField::Copy))
            .ok_or_else(|| {
                HostError::new(format!(
                    "unknown field '{}'",
                    String::from_utf8_lossy(bytes)
                ))
            })
    })?;
    match field? {
        PaintField::Style => {
            let style = parse_style_vm(ctx, &value)?;
            update_paint_field(
                ctx,
                &cell,
                |this| this.style = style,
                |paint| paint.style(style),
            )?;
        }
        PaintField::Join => {
            let join = parse_join_vm(ctx, &value)?;
            update_paint_field(
                ctx,
                &cell,
                |this| this.join = join,
                |paint| paint.join(join),
            )?;
        }
        PaintField::Cap => {
            let cap = parse_cap_vm(ctx, &value)?;
            update_paint_field(ctx, &cell, |this| this.cap = cap, |paint| paint.cap(cap))?;
        }
        PaintField::Thickness => {
            let thickness = check_f32_setter_vm(ctx, &value)?;
            if thickness.is_finite() {
                update_paint_field(
                    ctx,
                    &cell,
                    |this| this.thickness = thickness,
                    |paint| paint.thickness(thickness),
                )?;
            } else {
                report_non_finite_vm(
                    ctx,
                    "paint.thickness",
                    "was ignored",
                    &format!("{thickness}"),
                )?;
            }
        }
        PaintField::BlendMode => {
            let blend_mode = parse_blend_mode_vm(ctx, &value)?;
            update_paint_field(
                ctx,
                &cell,
                |this| this.blend_mode = blend_mode,
                |paint| {
                    paint.blend_mode(blend_mode);
                    paint.additiveness(
                        nux_runtime::source::shapes::paint::blend_mode::additiveness_for(
                            blend_mode, 255,
                        ),
                    );
                },
            )?;
        }
        PaintField::Feather => {
            let feather = check_f32_setter_vm(ctx, &value)?;
            if feather.is_finite() {
                update_paint_field(
                    ctx,
                    &cell,
                    |this| this.feather = feather,
                    |paint| paint.feather(feather),
                )?;
            } else {
                report_non_finite_vm(ctx, "paint.feather", "was ignored", &format!("{feather}"))?;
            }
        }
        PaintField::Color => {
            let color = color_value_vm(&value)?;
            update_paint_field(
                ctx,
                &cell,
                |this| this.color = color,
                |paint| paint.color(color),
            )?;
        }
        PaintField::Gradient => {
            let gradient = extract_gradient_vm(ctx, &value)?;
            let (render_paint, gradient_slot) = {
                let this = cell
                    .try_borrow()
                    .map_err(|_| HostError::new("Paint is in use"))?;
                (Rc::clone(&this.render_paint), Rc::clone(&this.gradient))
            };
            let mut paint = render_paint
                .try_borrow_mut()
                .map_err(|_| HostError::new("Paint is in use"))?;
            let prev_gradient = {
                let mut slot = gradient_slot
                    .try_borrow_mut()
                    .map_err(|_| HostError::new("Gradient is in use"))?;
                std::mem::replace(&mut *slot, gradient.clone())
            };
            crate::luau::with_lent_vm_result(ctx, || {
                paint.shader(gradient.as_ref().map(|g| &*g.shader));
                drop(prev_gradient);
                drop(gradient);
                Ok(())
            })?;
        }
        PaintField::GradientTransform => {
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
            update_paint_field(
                ctx,
                &cell,
                |this| this.gradient_transform = transform,
                |paint| paint.shader_transform(transform),
            )?;
        }
        PaintField::Copy => {
            return Err(HostError::new("unknown field 'copy'"));
        }
    }
    Ok(0)
}

fn check_f32_setter_vm(ctx: &vm::Vm, value: &vm::Value) -> std::result::Result<f32, HostError> {
    match value {
        vm::Value::Number(v) => Ok(*v as f32),
        vm::Value::Integer(v) => Ok(*v as f32),
        vm::Value::String(s) => s.with_bytes(ctx, |bytes| {
            let text = String::from_utf8_lossy(bytes);
            text.trim()
                .parse::<f64>()
                .map(|v| v as f32)
                .map_err(|_| HostError::raw("error converting Lua string to f32"))
        })?,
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

fn with_string_value_vm<R>(
    ctx: &vm::Vm,
    value: &vm::Value,
    f: impl FnOnce(&str) -> std::result::Result<R, HostError>,
) -> std::result::Result<R, HostError> {
    match value {
        vm::Value::String(s) => s.with_bytes(ctx, |bytes| {
            let text =
                std::str::from_utf8(bytes).map_err(|_| HostError::raw("expected UTF-8 string"))?;
            f(text)
        })?,
        _ => Err(HostError::raw("expected string")),
    }
}

fn parse_style_vm(
    ctx: &vm::Vm,
    value: &vm::Value,
) -> std::result::Result<RenderPaintStyle, HostError> {
    with_string_value_vm(ctx, value, |text| match text {
        "stroke" => Ok(RenderPaintStyle::Stroke),
        "fill" => Ok(RenderPaintStyle::Fill),
        other => Err(HostError::raw(format!(
            "'{other}' is not a valid PaintStyle"
        ))),
    })
}

pub(super) fn style_name(style: RenderPaintStyle) -> &'static str {
    match style {
        RenderPaintStyle::Stroke => "stroke",
        RenderPaintStyle::Fill => "fill",
    }
}

fn parse_join_vm(ctx: &vm::Vm, value: &vm::Value) -> std::result::Result<StrokeJoin, HostError> {
    with_string_value_vm(ctx, value, |text| match text {
        "miter" => Ok(StrokeJoin::Miter),
        "round" => Ok(StrokeJoin::Round),
        "bevel" => Ok(StrokeJoin::Bevel),
        other => Err(HostError::raw(format!(
            "'{other}' is not a valid StrokeJoin"
        ))),
    })
}

pub(super) fn join_name(join: StrokeJoin) -> &'static str {
    match join {
        StrokeJoin::Miter => "miter",
        StrokeJoin::Round => "round",
        StrokeJoin::Bevel => "bevel",
    }
}

fn parse_cap_vm(ctx: &vm::Vm, value: &vm::Value) -> std::result::Result<StrokeCap, HostError> {
    with_string_value_vm(ctx, value, |text| match text {
        "butt" => Ok(StrokeCap::Butt),
        "round" => Ok(StrokeCap::Round),
        "square" => Ok(StrokeCap::Square),
        other => Err(HostError::raw(format!(
            "'{other}' is not a valid StrokeCap"
        ))),
    })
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
    with_string_value_vm(ctx, value, |text| {
        parse_blend_mode_name(text).map_err(|e| HostError::raw(e.to_string()))
    })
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
    use nux_render_api::*;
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
    use nux_render_api::{NullFactory, PersistentFactory};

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

    #[test]
    fn paint_definition_ignores_integer_and_numeric_keys() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(NullFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        let (thickness, feather, bad_key_ok): (f32, f32, bool) = vm
            .eval(
                r#"
                local a = Paint.with({ [1] = "ignored", [2.5] = "also-ignored", thickness = 4 })
                local b = a:copy({ [1] = "ignored", feather = 2 })
                local ok = pcall(Paint.with, { [true] = "invalid" })
                return a.thickness, b.feather, ok
                "#,
            )
            .unwrap();

        assert_eq!(thickness, 4.0);
        assert_eq!(feather, 2.0);
        assert!(!bad_key_ok);
    }

    #[test]
    fn gradient_unknown_fields_return_nil() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(NullFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        let (direct_nil, via_paint_nil, write_ok): (bool, bool, bool) = vm
            .eval(
                r#"
                local g = Gradient.linear(Vector.xy(0, 0), Vector.xy(10, 0), {
                    { position = 0, color = 0xff000000 },
                    { position = 1, color = 0xffffffff },
                })
                local p = Paint.with({ gradient = g })
                local ok = pcall(function() g.unknown = 1 end)
                return g.unknown == nil, p.gradient.unknown == nil, ok
                "#,
            )
            .unwrap();

        assert!(direct_nil);
        assert!(via_paint_nil);
        assert!(!write_ok);
    }

    #[test]
    fn paint_factory_can_inspect_lua_vm_during_make_render_paint() {
        use nux_render_api::*;

        struct InspectingFactory {
            inner: NullFactory,
            lua: crate::luau::Lua,
            seen: Rc<RefCell<Vec<Result<String, String>>>>,
        }

        impl Factory for InspectingFactory {
            fn make_render_buffer(
                &mut self,
                kind: RenderBufferType,
                flags: RenderBufferFlags,
                size: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(kind, flags, size)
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
                self.inner
                    .make_linear_gradient(sx, sy, ex, ey, colors, stops)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                radius: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner
                    .make_radial_gradient(cx, cy, radius, colors, stops)
            }
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                let tag = self
                    .lua
                    .globals()
                    .get::<String>("factory_tag")
                    .map_err(|e| e.to_string());
                self.seen.borrow_mut().push(tag);
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        vm.lua().globals().set("factory_tag", "ok-tag").unwrap();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut factory = PersistentFactory::new(InspectingFactory {
            inner: NullFactory::new(),
            lua: vm.lua().clone(),
            seen: Rc::clone(&seen),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        vm.eval::<()>(
            r#"
            local a = Paint.new()
            local b = Paint.with({ thickness = 3 })
            local _ = b:copy({ feather = 1 })
            "#,
        )
        .unwrap();

        let seen = seen.borrow();
        assert_eq!(seen.len(), 3);
        for entry in seen.iter() {
            assert_eq!(entry.as_deref(), Ok("ok-tag"));
        }
    }

    #[cfg(panic = "unwind")]
    #[test]
    fn panicking_render_paint_setter_is_caught_inside_script_boundary() {
        use nux_render_api::*;
        use std::any::Any;

        struct PanickingPaint;
        impl RenderPaint for PanickingPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, _: ColorInt) {}
            fn thickness(&mut self, value: f32) {
                if value > 2.0 {
                    panic!("custom paint thickness rejected");
                }
            }
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }

        struct PanickingFactory(NullFactory);
        impl Factory for PanickingFactory {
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
                Box::new(PanickingPaint)
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.0.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(PanickingFactory(NullFactory::new()));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        let (ok_set, ok_with, ok_copy, after): (bool, bool, bool, i32) = vm
            .eval(
                r#"
                local p = Paint.new()
                local ok1 = pcall(function() p.thickness = 5 end)
                local ok2 = pcall(Paint.with, { thickness = 5 })
                local ok3 = pcall(function() return p:copy({ thickness = 5 }) end)
                return ok1, ok2, ok3, 1 + 2
                "#,
            )
            .unwrap();

        assert!(!ok_set);
        assert!(!ok_with);
        assert!(!ok_copy);
        assert_eq!(after, 3);
    }

    #[test]
    fn paint_setters_lend_vm_and_copy_releases_factory_before_applying_fields() {
        use nux_render_api::*;
        use std::any::Any;

        struct ReentrantPaint {
            lua: crate::luau::Lua,
            factory: Option<PersistentFactoryContext>,
            seen: Rc<RefCell<Vec<(Result<String, String>, bool)>>>,
        }

        impl ReentrantPaint {
            fn record(&self) {
                let tag = self
                    .lua
                    .globals()
                    .get::<String>("setter_tag")
                    .map_err(|e| e.to_string());
                let factory_free = self
                    .factory
                    .as_ref()
                    .is_some_and(|f| f.try_with_factory(|_| ()).is_some());
                self.seen.borrow_mut().push((tag, factory_free));
            }
        }

        impl RenderPaint for ReentrantPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {
                self.record();
            }
            fn color(&mut self, _: ColorInt) {
                self.record();
            }
            fn thickness(&mut self, _: f32) {
                self.record();
            }
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {
                self.record();
            }
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }

        struct ReentrantFactory {
            inner: NullFactory,
            lua: crate::luau::Lua,
            self_ctx: Rc<RefCell<Option<PersistentFactoryContext>>>,
            seen: Rc<RefCell<Vec<(Result<String, String>, bool)>>>,
        }

        impl Factory for ReentrantFactory {
            fn make_render_buffer(
                &mut self,
                kind: RenderBufferType,
                flags: RenderBufferFlags,
                size: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(kind, flags, size)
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
                self.inner
                    .make_linear_gradient(sx, sy, ex, ey, colors, stops)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                radius: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner
                    .make_radial_gradient(cx, cy, radius, colors, stops)
            }
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                Box::new(ReentrantPaint {
                    lua: self.lua.clone(),
                    factory: self.self_ctx.borrow().clone(),
                    seen: Rc::clone(&self.seen),
                })
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        vm.lua().globals().set("setter_tag", "debug label").unwrap();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let self_ctx = Rc::new(RefCell::new(None));
        let mut factory = PersistentFactory::new(ReentrantFactory {
            inner: NullFactory::new(),
            lua: vm.lua().clone(),
            self_ctx: Rc::clone(&self_ctx),
            seen: Rc::clone(&seen),
        });
        *self_ctx.borrow_mut() = factory.persistent_context();
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        vm.eval::<()>(
            r#"
            local a = Paint.new()
            a.thickness = 4
            local b = Paint.with({ color = 0xff112233 })
            local _ = b:copy({ feather = 2 })
            "#,
        )
        .unwrap();

        let seen = seen.borrow();
        // 1 (a.thickness) + 1 (Paint.with color) + 4 (copy snapshot: style, color, thickness, feather) + 1 (copy override feather) = 7
        assert_eq!(
            seen.len(),
            7,
            "expected 7 setter observations, got: {seen:?}"
        );
        for (tag, factory_free) in seen.iter() {
            assert_eq!(tag.as_deref(), Ok("debug label"));
            assert!(
                *factory_free,
                "factory must not remain borrowed during RenderPaint setters"
            );
        }
    }

    #[test]
    fn reentrant_paint_write_is_rejected_without_desyncing_cached_fields() {
        use nux_render_api::*;
        use std::any::Any;

        struct ReenteringPaint {
            lua: crate::luau::Lua,
            nested_outcomes: Rc<RefCell<Vec<bool>>>,
        }

        impl RenderPaint for ReenteringPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, _: ColorInt) {}
            fn thickness(&mut self, _: f32) {
                if let Ok(hook) = self.lua.globals().get::<crate::luau::Function>("reenter")
                    && let Ok((ok_color, ok_grad)) = hook.call::<(bool, bool)>(())
                {
                    self.nested_outcomes.borrow_mut().push(ok_color);
                    self.nested_outcomes.borrow_mut().push(ok_grad);
                }
            }
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }

        struct ReenteringFactory {
            inner: NullFactory,
            lua: crate::luau::Lua,
            nested_outcomes: Rc<RefCell<Vec<bool>>>,
        }

        impl Factory for ReenteringFactory {
            fn make_render_buffer(
                &mut self,
                kind: RenderBufferType,
                flags: RenderBufferFlags,
                size: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(kind, flags, size)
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
                self.inner
                    .make_linear_gradient(sx, sy, ex, ey, colors, stops)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                radius: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner
                    .make_radial_gradient(cx, cy, radius, colors, stops)
            }
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                Box::new(ReenteringPaint {
                    lua: self.lua.clone(),
                    nested_outcomes: Rc::clone(&self.nested_outcomes),
                })
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let nested_outcomes = Rc::new(RefCell::new(Vec::new()));
        let mut factory = PersistentFactory::new(ReenteringFactory {
            inner: NullFactory::new(),
            lua: vm.lua().clone(),
            nested_outcomes: Rc::clone(&nested_outcomes),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        let (color_after, grad_nil): (u32, bool) = vm
            .eval(
                r#"
                local p = Paint.new()
                local g = Gradient.linear(Vector.xy(0, 0), Vector.xy(10, 0), {
                    { position = 0, color = 0xff000000 },
                    { position = 1, color = 0xffffffff },
                })
                function reenter()
                    local ok_color = pcall(function() p.color = 0xff00ff00 end)
                    local ok_grad = pcall(function() p.gradient = g end)
                    return ok_color, ok_grad
                end
                p.thickness = 9
                return p.color, p.gradient == nil
                "#,
            )
            .unwrap();

        assert_eq!(nested_outcomes.borrow().as_slice(), &[false, false]);
        assert_eq!(color_after, 0xff00_0000);
        assert!(grad_nil);
    }

    #[cfg(panic = "unwind")]
    #[test]
    fn replaced_gradient_drop_panic_is_caught_inside_script_boundary() {
        use nux_render_api::*;
        use std::any::Any;

        struct PanickingShader(Box<dyn RenderShader>);
        impl RenderShader for PanickingShader {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn retain_shader(&self) -> Rc<dyn RenderShader> {
                self.0.retain_shader()
            }
            fn shader_identity(&self) -> usize {
                self.0.shader_identity()
            }
        }
        impl Drop for PanickingShader {
            fn drop(&mut self) {
                panic!("custom shader drop panic");
            }
        }

        struct PanickingShaderFactory(NullFactory);
        impl Factory for PanickingShaderFactory {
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
                Box::new(PanickingShader(
                    self.0.make_linear_gradient(sx, sy, ex, ey, colors, stops),
                ))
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
                self.0.make_render_paint()
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.0.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(PanickingShaderFactory(NullFactory::new()));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        vm.eval::<()>(
            r#"
            p = Paint.new()
            do
                local g = Gradient.linear(Vector.xy(0, 0), Vector.xy(10, 0), {
                    { position = 0, color = 0xff000000 },
                    { position = 1, color = 0xffffffff },
                })
                p.gradient = g
            end
            "#,
        )
        .unwrap();
        // Collect the temporary Lua userdata holding `g` so `p.gradient` owns
        // the last reference to `PanickingShader`.
        vm.lua().gc_collect().unwrap();

        let (ok, after): (bool, i32) = vm
            .eval(
                r#"
                local ok = pcall(function() p.gradient = nil end)
                return ok, 20 + 22
                "#,
            )
            .unwrap();
        assert!(!ok, "shader drop panic must be caught by pcall");
        assert_eq!(after, 42);
    }

    #[test]
    fn failed_paint_with_and_copy_drop_paint_inside_lent_vm() {
        use nux_render_api::*;
        use std::any::Any;

        struct InspectingDropPaint {
            lua: crate::luau::Lua,
            seen: Rc<RefCell<Vec<Result<String, String>>>>,
        }
        impl RenderPaint for InspectingDropPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, _: ColorInt) {}
            fn thickness(&mut self, _: f32) {}
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }
        impl Drop for InspectingDropPaint {
            fn drop(&mut self) {
                let tag = self
                    .lua
                    .globals()
                    .get::<String>("drop_tag")
                    .map_err(|e| e.to_string());
                self.seen.borrow_mut().push(tag);
            }
        }

        struct InspectingDropFactory {
            inner: NullFactory,
            lua: crate::luau::Lua,
            seen: Rc<RefCell<Vec<Result<String, String>>>>,
        }
        impl Factory for InspectingDropFactory {
            fn make_render_buffer(
                &mut self,
                kind: RenderBufferType,
                flags: RenderBufferFlags,
                size: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(kind, flags, size)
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
                self.inner
                    .make_linear_gradient(sx, sy, ex, ey, colors, stops)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                radius: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner
                    .make_radial_gradient(cx, cy, radius, colors, stops)
            }
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                Box::new(InspectingDropPaint {
                    lua: self.lua.clone(),
                    seen: Rc::clone(&self.seen),
                })
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        vm.lua().globals().set("drop_tag", "drop-ok").unwrap();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut factory = PersistentFactory::new(InspectingDropFactory {
            inner: NullFactory::new(),
            lua: vm.lua().clone(),
            seen: Rc::clone(&seen),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        let (ok_with, ok_copy): (bool, bool) = vm
            .eval(
                r#"
                base_paint = Paint.new()
                local ok1 = pcall(Paint.with, { style = "not-a-style" })
                local ok2 = pcall(function() return base_paint:copy({ style = "not-a-style" }) end)
                return ok1, ok2
                "#,
            )
            .unwrap();
        assert!(!ok_with);
        assert!(!ok_copy);
        let seen = seen.borrow();
        assert_eq!(
            seen.len(),
            2,
            "expected 2 dropped failed paints, got: {seen:?}"
        );
        for entry in seen.iter() {
            assert_eq!(entry.as_deref(), Ok("drop-ok"));
        }
    }

    #[cfg(panic = "unwind")]
    #[test]
    fn failed_paint_construction_drop_panic_is_caught_inside_script_boundary() {
        use nux_render_api::*;
        use std::any::Any;
        use std::cell::Cell;

        struct PanickingDropPaint {
            armed: Rc<Cell<bool>>,
        }
        impl RenderPaint for PanickingDropPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, _: ColorInt) {}
            fn thickness(&mut self, _: f32) {}
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }
        impl Drop for PanickingDropPaint {
            fn drop(&mut self) {
                if self.armed.get() {
                    panic!("custom paint drop panic");
                }
            }
        }

        struct PanickingDropFactory {
            inner: NullFactory,
            armed: Rc<Cell<bool>>,
        }
        impl Factory for PanickingDropFactory {
            fn make_render_buffer(
                &mut self,
                kind: RenderBufferType,
                flags: RenderBufferFlags,
                size: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(kind, flags, size)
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
                self.inner
                    .make_linear_gradient(sx, sy, ex, ey, colors, stops)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                radius: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner
                    .make_radial_gradient(cx, cy, radius, colors, stops)
            }
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                Box::new(PanickingDropPaint {
                    armed: Rc::clone(&self.armed),
                })
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let armed = Rc::new(Cell::new(false));
        let mut factory = PersistentFactory::new(PanickingDropFactory {
            inner: NullFactory::new(),
            armed: Rc::clone(&armed),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        vm.eval::<()>("base_paint = Paint.new()").unwrap();
        armed.set(true);
        let (ok_with, ok_copy, after): (bool, bool, i32) = vm
            .eval(
                r#"
                local ok1 = pcall(Paint.with, { style = "not-a-style" })
                local ok2 = pcall(function() return base_paint:copy({ style = "not-a-style" }) end)
                return ok1, ok2, 30 + 12
                "#,
            )
            .unwrap();
        armed.set(false);
        assert!(!ok_with);
        assert!(!ok_copy);
        assert_eq!(after, 42);
    }

    #[cfg(panic = "unwind")]
    #[test]
    fn paint_userdata_allocation_oom_drop_panic_is_caught_inside_script_boundary() {
        use nux_render_api::*;
        use std::any::Any;
        use std::cell::Cell;

        struct OomDropPaint {
            armed: Rc<Cell<bool>>,
        }
        impl RenderPaint for OomDropPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, _: ColorInt) {}
            fn thickness(&mut self, _: f32) {}
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }
        impl Drop for OomDropPaint {
            fn drop(&mut self) {
                if self.armed.get() {
                    panic!("oom paint drop panic");
                }
            }
        }

        struct OomDropFactory {
            inner: NullFactory,
            armed: Rc<Cell<bool>>,
        }
        impl Factory for OomDropFactory {
            fn make_render_buffer(
                &mut self,
                kind: RenderBufferType,
                flags: RenderBufferFlags,
                size: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(kind, flags, size)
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
                self.inner
                    .make_linear_gradient(sx, sy, ex, ey, colors, stops)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                radius: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner
                    .make_radial_gradient(cx, cy, radius, colors, stops)
            }
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                Box::new(OomDropPaint {
                    armed: Rc::clone(&self.armed),
                })
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let armed = Rc::new(Cell::new(false));
        let mut factory = PersistentFactory::new(OomDropFactory {
            inner: NullFactory::new(),
            armed: Rc::clone(&armed),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        // Pre-compile and hold a function so calling it needs minimal allocations,
        // then tighten the VM memory limit right at its current usage so userdata
        // allocation inside `Paint.new()` rejects and immediately drops the paint.
        let trigger: crate::luau::Function = vm
            .eval(
                r#"
                return function()
                    return pcall(Paint.new)
                end
                "#,
            )
            .unwrap();
        let used = vm.lua().used_memory();
        let prev_limit = vm.lua().set_memory_limit(used.saturating_add(16)).unwrap();
        armed.set(true);
        let outcome: crate::luau::Result<(bool, crate::luau::Value)> = trigger.call(());
        armed.set(false);
        let _ = vm.lua().set_memory_limit(prev_limit);

        match outcome {
            Ok((ok, _)) => assert!(!ok, "Paint.new must fail at tight memory limit"),
            Err(_) => {}
        }
        let after: i32 = vm.eval("return 21 + 21").unwrap();
        assert_eq!(after, 42);
    }
}
