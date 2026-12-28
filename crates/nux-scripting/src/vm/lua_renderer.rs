// Translated from:
// /Users/levi/dev/oss/rive-runtime/src/lua/renderer/lua_renderer.cpp
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(test)]
use crate::luau::AnyUserData;
use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{Error, Loan, Result, ScriptLoan, Table, reborrow_loan, with_lent_vm_result};
use nux_render_api::{Factory as RenderFactory, FillRule, RawPath, RenderCanvasFrame, Renderer};

use super::lua_image::{ScriptedImage, ScriptedImageSampler};
use super::lua_mat2d::ScriptedMat2D;
use super::lua_mesh::{ScriptedImageMeshInstances, ScriptedTriangleBuffer, ScriptedVertexBuffer};
use super::lua_paint::{ScriptedPaint, parse_blend_mode_name};
use super::lua_path::ScriptedPath;
use super::lua_renderer_library::RendererBindings;
use super::non_finite::{non_finite_matrix, report_skipped_call_vm};
use super::userdata_tags::{
    self, HostFn, borrow_tagged, borrow_tagged_mut, check_tagged_userdata,
    create_tagged_userdata_vm, dispatch_namecall, get_arg, get_string_arg,
    install_method_table_tag,
};
use crate::gpu_canvas::{GpuCanvasImage, with_gpu_canvas_image};

const RENDERER_METHODS: &[(&str, HostFn)] = &[
    (
        "drawImageMeshInstanced",
        renderer_draw_image_mesh_instanced,
    ),
    ("save", renderer_save),
    ("modulateOpacity", renderer_modulate_opacity),
    ("modulateColor", renderer_modulate_color),
    ("setColorModulation", renderer_set_color_modulation),
    ("restore", renderer_restore),
    ("transform", renderer_transform),
    ("clipPath", renderer_clip_path),
    ("drawPath", renderer_draw_path),
    ("drawImage", renderer_draw_image),
    ("drawImageMesh", renderer_draw_image_mesh),
];

struct RendererTagInstalled;

fn ensure_renderer_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<RendererTagInstalled>().is_some() {
        return Ok(());
    }
    install_method_table_tag(
        vm,
        userdata_tags::RENDERER,
        RENDERER_METHODS,
        &[("__namecall", renderer_namecall)],
    )?;
    vm.set_app_data(RendererTagInstalled);
    Ok(())
}

enum ScriptedImageCell {
    Image(Rc<RefCell<ScriptedImage>>),
    GpuCanvas(Rc<RefCell<GpuCanvasImage>>),
}

fn check_scripted_image_arg(
    ctx: &mut HostCtx<'_>,
    n: usize,
) -> std::result::Result<ScriptedImageCell, HostError> {
    let value = ctx.value(isize::try_from(n).unwrap_or(isize::MAX))?;
    let vm::Value::UserData(ud) = value else {
        return Err(userdata_tags::runtime_host_err("expected Image userdata"));
    };
    if let Ok(cell) = ud.cell::<ScriptedImage>(ctx) {
        return Ok(ScriptedImageCell::Image(cell));
    }
    if let Ok(cell) = ud.cell::<GpuCanvasImage>(ctx) {
        return Ok(ScriptedImageCell::GpuCanvas(cell));
    }
    Err(userdata_tags::runtime_host_err("expected Image userdata"))
}

#[inline(never)]
fn with_scripted_image_cell_dyn(
    image: &ScriptedImageCell,
    callback: &mut dyn FnMut(&dyn nux_render_api::RenderImage) -> Result<()>,
) -> Result<()> {
    match image {
        ScriptedImageCell::Image(cell) => {
            let image = crate::SafeRefCell::safe_borrow(cell)?;
            image.with_render_image(|img| callback(img))?
        }
        ScriptedImageCell::GpuCanvas(cell) => {
            let image = crate::SafeRefCell::safe_borrow(cell)?;
            with_gpu_canvas_image(&image, |img| callback(img))?
        }
    }
}

fn with_scripted_image_cell(
    image: &ScriptedImageCell,
    callback: impl FnOnce(&dyn nux_render_api::RenderImage) -> Result<()>,
) -> Result<()> {
    let mut callback = Some(callback);
    with_scripted_image_cell_dyn(image, &mut |img| {
        if let Some(cb) = callback.take() {
            cb(img)
        } else {
            Ok(())
        }
    })
}

impl RendererBindings {
    pub(super) fn call_draw(
        &self,
        table: &Table,
        factory: &mut dyn RenderFactory,
        renderer: &mut dyn Renderer,
        owner: Option<super::view_model::ScriptedPropertyListenerOwner>,
    ) -> Result<()> {
        self.call_draw_with_balance(table, factory, renderer, owner)
            .map(|_| ())
    }

    pub(super) fn call_draw_with_balance(
        &self,
        table: &Table,
        _factory: &mut dyn RenderFactory,
        renderer: &mut dyn Renderer,
        owner: Option<super::view_model::ScriptedPropertyListenerOwner>,
    ) -> Result<bool> {
        let lua = table.lua();
        // An e949 artboard instance may use a different factory facade. Its
        // borrowed renderer is independent of the VM's retained allocation
        // factory, which remains installed for script-created resources.
        let raw_table = table.raw()?.clone();
        let mut scope = RendererScope::new(renderer);
        let token = scope.token;
        let _property_owner = owner.map(|owner| {
            super::view_model::ScriptViewModelFrameContext::for_lua(&lua).enter_owner(owner)
        });
        let gpu_scope = super::enter_fast_gpu_scope(&lua);
        let mut renderer_cell: Option<Rc<RefCell<ScriptedRenderer>>> = None;
        let result = lua.with_vm(|vm| {
            ensure_renderer_tag(vm).map_err(Error::from)?;
            let ud = vm
                .create_userdata_tagged(
                    ScriptedRenderer {
                        target: RefCell::new(Some(RendererTarget::CallScoped(token))),
                        bindings: self.clone(),
                        save_count: Cell::new(0),
                        in_use: Cell::new(false),
                    },
                    userdata_tags::RENDERER,
                )
                .map_err(Error::from)?;
            renderer_cell = Some(ud.cell::<ScriptedRenderer>(vm).map_err(Error::from)?);
            // Legacy files advertise every optional method. C++ treats a
            // currently missing or non-function draw field as a balanced
            // no-op after installing the renderer userdata.
            let _ = raw_table
                .call_method_one_lent(
                    vm,
                    &mut scope as &mut dyn ScriptLoan,
                    "draw",
                    &[vm::Value::UserData(ud)],
                )
                .map_err(Error::from)?;
            Ok(())
        });
        super::exit_fast_gpu_scope(&lua, &gpu_scope);

        let balanced = match renderer_cell {
            Some(cell) => {
                let scripted_renderer = crate::SafeRefCell::safe_borrow(&cell)?;
                scripted_renderer.end(Some(&mut scope))
            }
            None => true,
        };
        result.map(|_| balanced)
    }
}

/// A renderer scope: the renderer one script call may draw into, lent to
/// that call ([`ScriptLoan`]). The script reaches it through the
/// `Renderer` userdata whose target names this scope's token; the loan
/// answers only to that token, and only while the call it was lent to
/// runs.
pub(super) struct RendererScope<'a> {
    token: u64,
    renderer: &'a mut dyn Renderer,
}

/// Renderer scope tokens: unique for the process, so a userdata kept from
/// one scope never names another.
static NEXT_RENDERER_TOKEN: AtomicU64 = AtomicU64::new(1);

impl<'a> RendererScope<'a> {
    pub(super) fn new(renderer: &'a mut dyn Renderer) -> Self {
        Self {
            token: NEXT_RENDERER_TOKEN.fetch_add(1, Ordering::Relaxed),
            renderer,
        }
    }
}

impl ScriptLoan for RendererScope<'_> {
    fn renderer(&mut self, token: u64) -> Option<&mut dyn Renderer> {
        if token == self.token {
            Some(&mut *self.renderer)
        } else {
            None
        }
    }
}

/// Marks a userdata's renderer as held by a host call until dropped.
struct InUse<'a>(&'a Cell<bool>);

impl<'a> InUse<'a> {
    fn enter(flag: &'a Cell<bool>) -> Self {
        flag.set(true);
        Self(flag)
    }
}

impl Drop for InUse<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

#[derive(Clone)]
enum RendererTarget {
    CallScoped(u64),
    CanvasFrame(Rc<RefCell<Box<dyn RenderCanvasFrame>>>),
}

pub(super) struct ScriptedRenderer {
    target: RefCell<Option<RendererTarget>>,
    pub(super) bindings: RendererBindings,
    save_count: Cell<usize>,
    /// Set while a host call holds this userdata's renderer: Lua run under
    /// that call (other than through a scope reborrowed from it) cannot
    /// reach the same renderer.
    in_use: Cell<bool>,
}

#[cold]
#[inline(never)]
fn already_borrowed() -> Error {
    Error::runtime("Renderer is already mutably borrowed by this callback")
}

#[cold]
#[inline(never)]
fn no_longer_valid() -> Error {
    Error::lua_l_runtime("Renderer is no longer valid.")
}

impl ScriptedRenderer {
    /// A `Renderer` userdata for a new scope over `renderer`, and that
    /// scope, to be lent to the call the userdata is passed to.
    #[cfg(test)]
    pub(super) fn create_call_scoped_userdata<'a>(
        lua: &crate::luau::Lua,
        renderer: &'a mut dyn Renderer,
        bindings: RendererBindings,
    ) -> Result<(AnyUserData, RendererScope<'a>)> {
        lua.with_vm(|vm| ensure_renderer_tag(vm).map_err(Error::from))?;
        let scope = RendererScope::new(renderer);
        let userdata = lua.create_tagged_userdata(
            Self {
                target: RefCell::new(Some(RendererTarget::CallScoped(scope.token))),
                bindings,
                save_count: Cell::new(0),
                in_use: Cell::new(false),
            },
            userdata_tags::RENDERER,
        )?;
        Ok((userdata, scope))
    }

    /// A `Renderer` userdata drawing into a canvas frame; with no frame
    /// (a deferred host gave the frame no renderer) it has no target, and
    /// every call on it is the "no longer valid" error.
    pub(super) fn create_canvas_userdata_vm(
        vm: &mut vm::Vm,
        frame: Option<Rc<RefCell<Box<dyn RenderCanvasFrame>>>>,
        bindings: RendererBindings,
    ) -> std::result::Result<(vm::AnyUserData, Rc<RefCell<Self>>), HostError> {
        ensure_renderer_tag(vm)?;
        let ud = create_tagged_userdata_vm(
            vm,
            Self {
                target: RefCell::new(frame.map(RendererTarget::CanvasFrame)),
                bindings,
                save_count: Cell::new(0),
                in_use: Cell::new(false),
            },
            userdata_tags::RENDERER,
        )?;
        let cell = ud.cell::<Self>(vm)?;
        Ok((ud, cell))
    }

    pub(super) fn set_canvas_frame(
        &self,
        frame: Option<Rc<RefCell<Box<dyn RenderCanvasFrame>>>>,
    ) -> std::result::Result<(), HostError> {
        let mut target = self
            .target
            .try_borrow_mut()
            .map_err(|_| userdata_tags::runtime_host_err("Renderer is already borrowed"))?;
        *target = frame.map(RendererTarget::CanvasFrame);
        Ok(())
    }

    /// Restores what the script saved and detaches the userdata from its
    /// target; whether the saves were balanced. `loan` is the scope's,
    /// for a call-scoped target.
    pub(super) fn end(&self, mut loan: Loan<'_>) -> bool {
        let balanced = self.save_count.get() == 0;
        while self.save_count.get() > 0 {
            if self
                .with_renderer_mut(reborrow_loan(&mut loan), |renderer| {
                    renderer.restore();
                    Ok(())
                })
                .is_err()
            {
                break;
            }
            self.save_count.set(self.save_count.get().saturating_sub(1));
        }
        if let Ok(mut target) = self.target.try_borrow_mut() {
            *target = None;
        }
        balanced
    }

    #[inline(never)]
    fn with_renderer_mut_dyn(
        &self,
        loan: Loan<'_>,
        callback: &mut dyn FnMut(&mut dyn Renderer) -> Result<()>,
    ) -> Result<()> {
        let target = self
            .target
            .try_borrow()
            .map_err(|_| already_borrowed())?
            .clone();
        match target.ok_or_else(no_longer_valid)? {
            RendererTarget::CallScoped(token) => {
                if self.in_use.get() {
                    return Err(already_borrowed());
                }
                let renderer = loan
                    .and_then(|loan| loan.renderer(token))
                    .ok_or_else(no_longer_valid)?;
                let _in_use = InUse::enter(&self.in_use);
                callback(renderer)
            }
            RendererTarget::CanvasFrame(frame) => {
                let mut frame = frame.try_borrow_mut().map_err(|_| already_borrowed())?;
                callback(frame.renderer())
            }
        }
    }

    /// Runs `callback` with the renderer this userdata targets: the
    /// canvas frame's, or, for a call-scoped target, the one `loan` lends
    /// to its scope.
    pub(super) fn with_renderer_mut<R>(
        &self,
        loan: Loan<'_>,
        callback: impl FnOnce(&mut dyn Renderer) -> Result<R>,
    ) -> Result<R> {
        let mut callback = Some(callback);
        let mut out = None;
        self.with_renderer_mut_dyn(loan, &mut |renderer| {
            if let Some(cb) = callback.take() {
                out = Some(cb(renderer)?);
            }
            Ok(())
        })?;
        out.ok_or_else(no_longer_valid)
    }

    #[inline(never)]
    fn save(&self, loan: Loan<'_>) -> Result<()> {
        self.with_renderer_mut_dyn(loan, &mut |renderer| {
            renderer.save();
            Ok(())
        })?;
        self.save_count.set(self.save_count.get().saturating_add(1));
        Ok(())
    }

    #[inline(never)]
    fn restore(&self, loan: Loan<'_>) -> Result<()> {
        if self.save_count.get() == 0 {
            return Err(Error::runtime("Renderer save/restore stack was unbalanced"));
        }
        self.with_renderer_mut_dyn(loan, &mut |renderer| {
            renderer.restore();
            Ok(())
        })?;
        self.save_count.set(self.save_count.get().saturating_sub(1));
        Ok(())
    }
}

/// Reports `call` as skipped for `what`, and hides the rest of the
/// current save scope with a clip of no area: the renderer then draws
/// nothing there, whichever call draws, and its own restore ends it.
#[inline(never)]
fn hide_rest_of_scope_vm(
    vm: &mut vm::Vm,
    cell: &Rc<RefCell<ScriptedRenderer>>,
    loan: Loan<'_>,
    call: &'static str,
    what: &str,
) -> std::result::Result<(), HostError> {
    with_lent_vm_result(vm, || {
        let this = borrow_tagged(cell, "Renderer")?;
        this.bindings
            .with_factory(|factory| {
                // A path with no area, not one with no points: the SVG renderer
                // skips a clip with no points.
                let mut no_area = RawPath::new();
                no_area.move_to(0.0, 0.0);
                no_area.line_to(0.0, 0.0);
                no_area.close();
                let no_area = factory.make_render_path(no_area, FillRule::NonZero);
                this.with_renderer_mut(loan, |renderer| {
                    renderer.clip_path(no_area.as_ref());
                    Ok(())
                })
            })
            .map_err(Error::into_host)
    })?;
    report_skipped_call_vm(vm, call, what)
}

#[inline(never)]
fn skip_with_valid_renderer(
    vm: &mut vm::Vm,
    cell: &Rc<RefCell<ScriptedRenderer>>,
    loan: Loan<'_>,
    call: &'static str,
    what: &str,
) -> std::result::Result<usize, HostError> {
    with_lent_vm_result(vm, || {
        let this = borrow_tagged(cell, "Renderer")?;
        this.with_renderer_mut(loan, |_| Ok(()))
            .map_err(Error::into_host)
    })?;
    report_skipped_call_vm(vm, call, what)?;
    Ok(0)
}

#[inline(never)]
fn check_renderer(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedRenderer>>, HostError> {
    check_tagged_userdata::<ScriptedRenderer>(ctx, 1, userdata_tags::RENDERER, "Renderer")
}

fn renderer_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    dispatch_namecall(ctx, "Renderer", RENDERER_METHODS)
}

fn renderer_save(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_renderer(ctx)?;
    let (vm, loan) = ctx.vm_and_loan();
    with_lent_vm_result(vm, || {
        let this = borrow_tagged(&cell, "Renderer")?;
        this.save(loan).map_err(Error::into_host)
    })?;
    Ok(0)
}

fn renderer_restore(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_renderer(ctx)?;
    let (vm, loan) = ctx.vm_and_loan();
    with_lent_vm_result(vm, || {
        let this = borrow_tagged(&cell, "Renderer")?;
        this.restore(loan).map_err(Error::into_host)
    })?;
    Ok(0)
}

fn renderer_modulate_opacity(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_renderer(ctx)?;
    let opacity = get_arg::<f32>(ctx, 2)?;
    let (vm, loan) = ctx.vm_and_loan();
    if !opacity.is_finite() {
        hide_rest_of_scope_vm(
            vm,
            &cell,
            loan,
            "renderer:modulateOpacity",
            &format!("the opacity ({opacity})"),
        )?;
        return Ok(0);
    }
    with_lent_vm_result(vm, || {
        let this = borrow_tagged(&cell, "Renderer")?;
        this.with_renderer_mut(loan, |renderer| {
            renderer.modulate_opacity(opacity);
            Ok(())
        })
        .map_err(Error::into_host)
    })?;
    Ok(0)
}

#[inline(never)]
fn renderer_modulate_color_impl(
    ctx: &mut HostCtx<'_>,
    replace: bool,
) -> std::result::Result<usize, HostError> {
    let cell = check_renderer(ctx)?;
    let color = get_arg::<u32>(ctx, 2)?;
    let (vm, loan) = ctx.vm_and_loan();
    with_lent_vm_result(vm, || {
        let this = borrow_tagged(&cell, "Renderer")?;
        this.with_renderer_mut(loan, |renderer| {
            renderer.modulate_color(color, replace);
            Ok(())
        })
        .map_err(Error::into_host)
    })?;
    Ok(0)
}

fn renderer_modulate_color(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    renderer_modulate_color_impl(ctx, false)
}

fn renderer_set_color_modulation(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    renderer_modulate_color_impl(ctx, true)
}

fn renderer_transform(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_renderer(ctx)?;
    let matrix_cell =
        check_tagged_userdata::<ScriptedMat2D>(ctx, 2, userdata_tags::MAT2D, "Mat2D")?;
    let matrix = borrow_tagged(&matrix_cell, "Mat2D")?.0;
    let (vm, loan) = ctx.vm_and_loan();
    if let Some(values) = non_finite_matrix(&matrix) {
        hide_rest_of_scope_vm(
            vm,
            &cell,
            loan,
            "renderer:transform",
            &format!("the matrix {values}"),
        )?;
        return Ok(0);
    }
    with_lent_vm_result(vm, || {
        let this = borrow_tagged(&cell, "Renderer")?;
        this.with_renderer_mut(loan, |renderer| {
            renderer.transform(matrix);
            Ok(())
        })
        .map_err(Error::into_host)
    })?;
    Ok(0)
}

fn renderer_clip_path(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_renderer(ctx)?;
    let path_cell = check_tagged_userdata::<ScriptedPath>(ctx, 2, userdata_tags::PATH, "Path")?;
    let non_finite = borrow_tagged(&path_cell, "Path")?.non_finite_point();
    let (vm, loan) = ctx.vm_and_loan();
    if let Some(point) = non_finite {
        hide_rest_of_scope_vm(
            vm,
            &cell,
            loan,
            "renderer:clipPath",
            &format!("the path's point {point}"),
        )?;
        return Ok(0);
    }
    let budget = super::host_memory_budget::HostMemoryBudget::for_vm(vm);
    with_lent_vm_result(vm, || {
        let this = borrow_tagged(&cell, "Renderer")?;
        let mut path = borrow_tagged_mut(&path_cell, "Path")?;
        let factory_epoch = this.bindings.factory_epoch();
        let path_cache = this.bindings.path_cache();
        this.bindings
            .with_factory(|factory| {
                let render_frame_id = this.bindings.resolve_render_frame_id(factory);
                let shared_path = path.render_path(
                    factory,
                    render_frame_id,
                    factory_epoch,
                    path_cache,
                    &budget,
                )?;
                drop(path);
                this.with_renderer_mut(loan, |renderer| {
                    let render_path = crate::SafeRefCell::safe_borrow(&shared_path.path)?;
                    renderer.clip_path(render_path.as_ref());
                    Ok(())
                })
            })
            .map_err(Error::into_host)
    })?;
    Ok(0)
}

fn renderer_draw_path(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_renderer(ctx)?;
    let path_cell = check_tagged_userdata::<ScriptedPath>(ctx, 2, userdata_tags::PATH, "Path")?;
    let paint_cell = check_tagged_userdata::<ScriptedPaint>(ctx, 3, userdata_tags::PAINT, "Paint")?;
    let non_finite = borrow_tagged(&path_cell, "Path")?
        .non_finite_point()
        .map(|point| format!("the path's point {point}"));
    let (vm, loan) = ctx.vm_and_loan();
    if let Some(what) = non_finite {
        return skip_with_valid_renderer(vm, &cell, loan, "renderer:drawPath", &what);
    }
    let budget = super::host_memory_budget::HostMemoryBudget::for_vm(vm);
    with_lent_vm_result(vm, || {
        let this = borrow_tagged(&cell, "Renderer")?;
        let mut path = borrow_tagged_mut(&path_cell, "Path")?;
        let paint = borrow_tagged(&paint_cell, "Paint")?;
        let factory_epoch = this.bindings.factory_epoch();
        let path_cache = this.bindings.path_cache();
        this.bindings
            .with_factory(|factory| {
                let render_frame_id = this.bindings.resolve_render_frame_id(factory);
                let shared_path = path.render_path(
                    factory,
                    render_frame_id,
                    factory_epoch,
                    path_cache,
                    &budget,
                )?;
                drop(path);
                this.with_renderer_mut(loan, |renderer| {
                    paint.render_paint.mark_drawn(render_frame_id);
                    let render_path = crate::SafeRefCell::safe_borrow(&shared_path.path)?;
                    let paint = crate::SafeRefCell::safe_borrow(&paint.render_paint.paint)?;
                    renderer.draw_path(render_path.as_ref(), paint.as_ref());
                    Ok(())
                })
            })
            .map_err(Error::into_host)
    })?;
    Ok(0)
}

fn renderer_draw_image(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_renderer(ctx)?;
    let image_cell = check_scripted_image_arg(ctx, 2)?;
    let sampler_cell = ctx.check_userdata::<ScriptedImageSampler>(3, "ImageSampler")?;
    let sampler = borrow_tagged(&sampler_cell, "ImageSampler")?.0;
    let blend_mode = get_string_arg(ctx, 4)?;
    let opacity = get_arg::<f32>(ctx, 5)?;
    let blend_mode = parse_blend_mode_name(&blend_mode).map_err(Error::into_host)?;
    let (vm, loan) = ctx.vm_and_loan();
    if !opacity.is_finite() {
        return skip_with_valid_renderer(
            vm,
            &cell,
            loan,
            "renderer:drawImage",
            &format!("the opacity ({opacity})"),
        );
    }
    with_lent_vm_result(vm, || {
        let this = borrow_tagged(&cell, "Renderer")?;
        with_scripted_image_cell(&image_cell, |image| {
            this.with_renderer_mut(loan, |renderer| {
                renderer.draw_image(Some(image), sampler, blend_mode, opacity);
                Ok(())
            })
        })
        .map_err(Error::into_host)
    })?;
    Ok(0)
}

struct MeshDrawArgs {
    cell: Rc<RefCell<ScriptedRenderer>>,
    image_cell: ScriptedImageCell,
    sampler: nux_render_api::ImageSampler,
    vertices_cell: Rc<RefCell<ScriptedVertexBuffer>>,
    uvs_cell: Rc<RefCell<ScriptedVertexBuffer>>,
    indices_cell: Rc<RefCell<ScriptedTriangleBuffer>>,
    vertex_count: u32,
    index_count: u32,
}

#[inline(never)]
fn parse_mesh_draw_args(ctx: &mut HostCtx<'_>) -> std::result::Result<MeshDrawArgs, HostError> {
    let cell = check_renderer(ctx)?;
    let image_cell = check_scripted_image_arg(ctx, 2)?;
    let sampler_cell = ctx.check_userdata::<ScriptedImageSampler>(3, "ImageSampler")?;
    let sampler = borrow_tagged(&sampler_cell, "ImageSampler")?.0;
    let vertices_cell = ctx.check_userdata::<ScriptedVertexBuffer>(4, "VertexBuffer")?;
    let uvs_cell = ctx.check_userdata::<ScriptedVertexBuffer>(5, "VertexBuffer")?;
    let indices_cell = ctx.check_userdata::<ScriptedTriangleBuffer>(6, "TriangleBuffer")?;
    Ok(MeshDrawArgs {
        cell,
        image_cell,
        sampler,
        vertices_cell,
        uvs_cell,
        indices_cell,
        vertex_count: 0,
        index_count: 0,
    })
}

#[inline(never)]
fn validate_mesh_draw_counts(args: &mut MeshDrawArgs) -> std::result::Result<(), HostError> {
    let vertex_count = borrow_tagged(&args.vertices_cell, "VertexBuffer")?.len();
    let uv_count = borrow_tagged(&args.uvs_cell, "VertexBuffer")?.len();
    let index_count = {
        let indices = borrow_tagged(&args.indices_cell, "TriangleBuffer")?;
        // Preserve the existing approved Rust host bounds boundary.
        indices
            .validate_for_vertices(vertex_count, uv_count)
            .map_err(Error::into_host)?;
        indices.len()
    };
    args.vertex_count = u32::try_from(vertex_count)
        .map_err(|_| userdata_tags::runtime_host_err("vertex count exceeds u32"))?;
    args.index_count = u32::try_from(index_count)
        .map_err(|_| userdata_tags::runtime_host_err("index count exceeds u32"))?;
    Ok(())
}

#[inline(never)]
fn non_finite_mesh_vertices(args: &MeshDrawArgs) -> std::result::Result<Option<String>, HostError> {
    if let Some(vertex) = borrow_tagged(&args.vertices_cell, "VertexBuffer")?.non_finite_vertex() {
        return Ok(Some(format!("the vertex {vertex}")));
    }
    if let Some(uv) = borrow_tagged(&args.uvs_cell, "VertexBuffer")?.non_finite_vertex() {
        return Ok(Some(format!("the uv {uv}")));
    }
    Ok(None)
}

#[inline(never)]
fn update_mesh_buffers(
    this: &ScriptedRenderer,
    args: &MeshDrawArgs,
) -> std::result::Result<(), HostError> {
    this.bindings
        .with_factory(|factory| {
            // Borrow and drop each guard independently so aliased vertices/uvs
            // pointing at the same VertexBuffer never conflict.
            crate::SafeRefCell::safe_borrow_mut(&args.vertices_cell)?.update(factory);
            crate::SafeRefCell::safe_borrow_mut(&args.uvs_cell)?.update(factory);
            crate::SafeRefCell::safe_borrow_mut(&args.indices_cell)?.update(factory);
            Ok(())
        })
        .map_err(Error::into_host)
}

#[inline(never)]
fn draw_image_mesh_with_buffers(
    vm: &mut vm::Vm,
    loan: Loan<'_>,
    args: &MeshDrawArgs,
    draw: &mut dyn FnMut(
        &mut dyn Renderer,
        &dyn nux_render_api::RenderImage,
        Option<&dyn nux_render_api::RenderBuffer>,
        Option<&dyn nux_render_api::RenderBuffer>,
        Option<&dyn nux_render_api::RenderBuffer>,
    ) -> Result<()>,
) -> std::result::Result<(), HostError> {
    with_lent_vm_result(vm, || {
        let this = borrow_tagged(&args.cell, "Renderer")?;
        update_mesh_buffers(&this, args)?;
        let vertices = borrow_tagged(&args.vertices_cell, "VertexBuffer")?;
        let uvs = borrow_tagged(&args.uvs_cell, "VertexBuffer")?;
        let indices = borrow_tagged(&args.indices_cell, "TriangleBuffer")?;
        with_scripted_image_cell(&args.image_cell, |image| {
            this.with_renderer_mut(loan, |renderer| {
                draw(
                    renderer,
                    image,
                    vertices.render_buffer(),
                    uvs.render_buffer(),
                    indices.render_buffer(),
                )
            })
        })
        .map_err(Error::into_host)
    })
}

fn renderer_draw_image_mesh(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let mut args = parse_mesh_draw_args(ctx)?;
    let blend_mode = get_string_arg(ctx, 7)?;
    let opacity = get_arg::<f32>(ctx, 8)?;
    let blend_mode = parse_blend_mode_name(&blend_mode).map_err(Error::into_host)?;
    validate_mesh_draw_counts(&mut args)?;

    let non_finite = match non_finite_mesh_vertices(&args)? {
        Some(what) => Some(what),
        None => (!opacity.is_finite()).then(|| format!("the opacity ({opacity})")),
    };
    let (vm, loan) = ctx.vm_and_loan();
    if let Some(what) = non_finite {
        return skip_with_valid_renderer(vm, &args.cell, loan, "renderer:drawImageMesh", &what);
    }
    draw_image_mesh_with_buffers(vm, loan, &args, &mut |renderer, image, verts, uvs, indices| {
        renderer.draw_image_mesh(
            Some(image),
            args.sampler,
            verts,
            uvs,
            indices,
            args.vertex_count,
            args.index_count,
            blend_mode,
            opacity,
        );
        Ok(())
    })?;
    Ok(0)
}

fn renderer_draw_image_mesh_instanced(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<usize, HostError> {
    let mut args = parse_mesh_draw_args(ctx)?;
    let instances_cell = ctx.check_userdata::<ScriptedImageMeshInstances>(7, "MeshInstances")?;
    validate_mesh_draw_counts(&mut args)?;

    // Hold the exclusive `MeshInstances` borrow from finite-value validation
    // through `commit()` so a re-entrant factory upload cannot mutate staged
    // instances after they have been validated.
    let mut instances = Some(borrow_tagged_mut(&instances_cell, "MeshInstances")?);
    let non_finite = match non_finite_mesh_vertices(&args)? {
        Some(what) => Some(what),
        None => instances
            .as_ref()
            .and_then(|i| i.non_finite_instance()),
    };
    let (vm, loan) = ctx.vm_and_loan();
    if let Some(what) = non_finite {
        drop(instances);
        return skip_with_valid_renderer(
            vm,
            &args.cell,
            loan,
            "renderer:drawImageMeshInstanced",
            &what,
        );
    }
    draw_image_mesh_with_buffers(vm, loan, &args, &mut |renderer, image, verts, uvs, indices| {
        let committed_instances = {
            let mut guard = instances
                .take()
                .ok_or_else(|| Error::runtime("MeshInstances borrow missing"))?;
            // Validation above must succeed before staged writes reach
            // the renderer, once for all writes since its last draw.
            guard.commit();
            guard.instances.clone()
            // The renderer may re-enter scripting. Its retained data
            // is independent of subsequent writes to the staging vec.
        };
        renderer.draw_image_mesh_instanced(
            Some(image),
            args.sampler,
            verts,
            uvs,
            indices,
            args.vertex_count,
            args.index_count,
            Some(&committed_instances),
        );
        Ok(())
    })?;
    Ok(0)
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::*;
    use crate::vm::ScriptVm;
    use nux_render_api::{PersistentFactory, RecordingFactory};
    use crate::{NoopScriptHost, ScriptInstance};

    #[derive(Default)]
    struct InstanceRecorder {
        draws: Vec<Vec<nux_render_api::ImageMeshInstanceData>>,
        drew_while_editing: bool,
    }

    impl Renderer for InstanceRecorder {
        fn save(&mut self) {}
        fn restore(&mut self) {}
        fn transform(&mut self, _: nux_render_api::Mat2D) {}
        fn draw_path(
            &mut self,
            _: &dyn nux_render_api::RenderPath,
            _: &dyn nux_render_api::RenderPaint,
        ) {
        }
        fn clip_path(&mut self, _: &dyn nux_render_api::RenderPath) {}
        fn modulate_opacity(&mut self, _: f32) {}
        fn draw_image(
            &mut self,
            _: Option<&dyn nux_render_api::RenderImage>,
            _: nux_render_api::ImageSampler,
            _: nux_render_api::BlendMode,
            _: f32,
        ) {
        }
        fn draw_image_mesh(
            &mut self,
            _: Option<&dyn nux_render_api::RenderImage>,
            _: nux_render_api::ImageSampler,
            _: Option<&dyn nux_render_api::RenderBuffer>,
            _: Option<&dyn nux_render_api::RenderBuffer>,
            _: Option<&dyn nux_render_api::RenderBuffer>,
            _: u32,
            _: u32,
            _: nux_render_api::BlendMode,
            _: f32,
        ) {
        }
        fn draw_image_mesh_instanced(
            &mut self,
            _: Option<&dyn nux_render_api::RenderImage>,
            _: nux_render_api::ImageSampler,
            _: Option<&dyn nux_render_api::RenderBuffer>,
            _: Option<&dyn nux_render_api::RenderBuffer>,
            _: Option<&dyn nux_render_api::RenderBuffer>,
            _: u32,
            _: u32,
            instances: Option<&nux_render_api::ImageMeshInstancesHandle>,
        ) {
            let instances = instances.unwrap().borrow();
            self.drew_while_editing |= instances.is_editing();
            self.draws.push(instances.instance_data().to_vec());
        }
    }

    // Literal script from upstream scripting_mesh_test.cpp. The final return
    // exposes the handle to the Rust harness instead of a CountingFactory;
    // its ordinary storage already counts edits and tracks end_edit balance.
    const MESH_INSTANCES_SOURCE: &str = r#"local vertices = VertexBuffer()
vertices:add(Vector.xy(0, 0), Vector.xy(1, 0), Vector.xy(1, 1))
local uvs = VertexBuffer()
uvs:add(Vector.xy(0, 0), Vector.xy(1, 0), Vector.xy(1, 1))
local triangles = TriangleBuffer()
triangles:add(0, 1, 2)
local sampler = ImageSampler('clamp', 'clamp', 'bilinear')
local instances = MeshInstances()

function fill(count: number, opacity: number)
  instances:resize(count)
  for i = 0, count - 1 do
    instances:set(i, Mat2D.withTranslation(i, 0), opacity, 0.25, Vector.xy(0.5, 0), Vector.xy(0.5, 1))
  end
end

function grow(count: number)
  for i = 0, count - 1 do
    instances:resize(i + 1)
    instances:set(i, Mat2D.withTranslation(10 + i, 0))
  end
end

function setPastEnd(): string
  instances:resize(2)
  local ok, message = pcall(function()
    instances:set(2, Mat2D.identity())
  end)
  return message
end

function render(renderer: Renderer, image: Image)
  renderer:drawImageMeshInstanced(image, sampler, vertices, uvs, triangles, instances)
end
return instances
"#;

    struct MeshInstancesTest {
        vm: ScriptVm,
        factory: PersistentFactory<RecordingFactory>,
        instances: nux_render_api::ImageMeshInstancesHandle,
    }
    impl MeshInstancesTest {
        fn new() -> Self {
            let vm = ScriptVm::new();
            let mut factory = PersistentFactory::new(RecordingFactory::new());
            vm.install_render_factory(&mut factory).unwrap();
            vm.install_rive_globals().unwrap();
            let instances: AnyUserData = vm.eval(MESH_INSTANCES_SOURCE).unwrap();
            let instances = instances
                .borrow::<ScriptedImageMeshInstances>()
                .unwrap()
                .instances
                .clone();
            Self {
                vm,
                factory,
                instances,
            }
        }
        fn commits(&self) -> usize {
            let instances = self.instances.borrow();
            assert!(!instances.is_editing());
            instances.edit_count()
        }
        fn fill(&self, count: usize, opacity: f32) {
            self.vm
                .lua()
                .globals()
                .get::<crate::luau::Function>("fill")
                .unwrap()
                .call::<()>((count, opacity))
                .unwrap();
        }
        fn render(&mut self, recorder: &mut InstanceRecorder) {
            let lua = self.vm.lua();
            let (renderer, mut scope) = ScriptedRenderer::create_call_scoped_userdata(
                lua,
                recorder,
                self.vm.renderer_bindings.clone(),
            )
            .unwrap();
            let image = self.factory.borrow_mut().decode_image(&[1]).unwrap();
            let image = super::super::lua_image::create_scripted_image(
                lua,
                ScriptedImage::from_render_image(image),
            )
            .unwrap();
            lua.globals()
                .get::<crate::luau::Function>("render")
                .unwrap()
                .call_lent::<()>(&mut scope, (renderer.clone(), image))
                .unwrap();
            assert!(
                renderer
                    .borrow::<ScriptedRenderer>()
                    .unwrap()
                    .end(Some(&mut scope))
            );
        }
    }

    #[test]
    fn mesh_instances_set_commits_once_per_draw() {
        let mut vm = MeshInstancesTest::new();
        let mut recorder = InstanceRecorder::default();
        vm.fill(100, 0.5);
        assert_eq!(vm.commits(), 0);
        vm.render(&mut recorder);
        assert_eq!(vm.commits(), 1);
        assert!(!recorder.drew_while_editing);
        assert_eq!(recorder.draws.len(), 1);
        assert_eq!(recorder.draws[0].len(), 100);
        let seventh = recorder.draws[0][7];
        assert_eq!(seventh.transform.0[4], 7.0);
        assert_eq!(seventh.opacity, 0.5);
        assert_eq!(seventh.additiveness, 0.25);
        assert_eq!(seventh.uv_translate, [0.5, 0.0]);
        assert_eq!(seventh.uv_scale, [0.5, 1.0]);
        vm.fill(100, 0.75);
        vm.render(&mut recorder);
        assert_eq!(vm.commits(), 2);
        assert_eq!(recorder.draws.len(), 2);
        assert_eq!(recorder.draws[1][99].opacity, 0.75);
        vm.render(&mut recorder);
        assert_eq!(vm.commits(), 2);
        assert_eq!(recorder.draws.len(), 3);
        assert_eq!(recorder.draws[2][99].opacity, 0.75);
    }

    #[test]
    fn a_renderer_userdata_reaches_only_its_own_scope_while_that_scope_is_lent() {
        // Replaces the stack-order test of the thread-local registry: scopes
        // are borrows now, so they cannot end out of order. Each userdata
        // reaches its renderer only through the loan of its own scope.
        let vm = ScriptVm::new();
        let lua = vm.lua();
        let mut first = InstanceRecorder::default();
        let mut second = InstanceRecorder::default();
        let (outer, mut outer_scope) = ScriptedRenderer::create_call_scoped_userdata(
            lua,
            &mut first,
            vm.renderer_bindings.clone(),
        )
        .unwrap();
        let (inner, mut inner_scope) = ScriptedRenderer::create_call_scoped_userdata(
            lua,
            &mut second,
            vm.renderer_bindings.clone(),
        )
        .unwrap();
        let inner_renderer = inner.borrow::<ScriptedRenderer>().unwrap();
        let outer_renderer = outer.borrow::<ScriptedRenderer>().unwrap();
        assert!(
            inner_renderer
                .with_renderer_mut(Some(&mut inner_scope), |_| Ok(()))
                .is_ok()
        );
        let error = outer_renderer
            .with_renderer_mut(Some(&mut inner_scope), |_| Ok(()))
            .unwrap_err();
        assert!(error.to_string().contains("no longer valid"), "{error}");
        assert!(
            outer_renderer
                .with_renderer_mut(Some(&mut outer_scope), |_| Ok(()))
                .is_ok()
        );
        // Without a loan (a call that did not carry the scope) neither does.
        let error = inner_renderer
            .with_renderer_mut(None, |_| Ok(()))
            .unwrap_err();
        assert!(error.to_string().contains("no longer valid"), "{error}");
        assert!(inner_renderer.end(Some(&mut inner_scope)));
        assert!(
            inner_renderer
                .with_renderer_mut(Some(&mut inner_scope), |_| Ok(()))
                .is_err()
        );
    }

    #[test]
    fn mesh_instances_past_the_vm_budget_are_a_script_error() {
        use super::super::lua_mesh::MAX_IMAGE_MESH_INSTANCES;
        let vm = MeshInstancesTest::new();
        let lua = vm.vm.lua();
        lua.globals()
            .set("limit", MAX_IMAGE_MESH_INSTANCES)
            .unwrap();
        lua.load(
            r#"
            local a = MeshInstances()
            local ok, err = pcall(function() a:resize(limit + 1) end)
            assert(not ok and string.find(tostring(err), "at most " .. limit), tostring(err))
            ok, err = pcall(function() a:resize(4294967295) end)
            assert(not ok and string.find(tostring(err), "at most " .. limit), tostring(err))
            ok, err = pcall(function() return MeshInstances(limit + 1) end)
            assert(not ok and string.find(tostring(err), "at most " .. limit), tostring(err))
            -- The budget is per VM and across objects. A shrink refunds
            -- nothing (the renderer keeps its capacity); a drop refunds all.
            a:resize(limit)
            local b = MeshInstances()
            assert(not pcall(function() b:resize(1) end))
            a:resize(0)
            assert(not pcall(function() b:resize(1) end))
            a = nil
            b = nil
        "#,
        )
        .exec()
        .unwrap();
        lua.gc_collect().unwrap();
        lua.load(
            r#"
            local c = MeshInstances(limit)
            c:resize(limit - 1)
            c:set(limit - 2, Mat2D.identity())
        "#,
        )
        .exec()
        .unwrap();
    }

    #[test]
    fn mesh_instances_resize_keeps_earlier_sets_and_commits_once_per_draw() {
        let mut vm = MeshInstancesTest::new();
        let mut recorder = InstanceRecorder::default();
        vm.vm
            .lua()
            .globals()
            .get::<crate::luau::Function>("grow")
            .unwrap()
            .call::<()>(100)
            .unwrap();
        assert_eq!(vm.commits(), 0);
        vm.render(&mut recorder);
        assert_eq!(vm.commits(), 1);
        assert!(!recorder.drew_while_editing);
        assert_eq!(recorder.draws.len(), 1);
        assert_eq!(recorder.draws[0].len(), 100);
        for i in 0..100 {
            assert_eq!(recorder.draws[0][i].transform.0[4], 10.0 + i as f32);
        }
    }

    #[test]
    fn mesh_instances_set_rejects_an_index_past_the_end() {
        let vm = MeshInstancesTest::new();
        let message = vm
            .vm
            .lua()
            .globals()
            .get::<crate::luau::Function>("setPastEnd")
            .unwrap()
            .call::<String>(())
            .unwrap();
        assert!(
            message.contains("index 2 is past the end of MeshInstances"),
            "{message}"
        );
    }

    #[test]
    fn mesh_instances_luau_defaults_resize_set_and_instanced_draw() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let image = factory.borrow_mut().decode_image(&[1]).unwrap();
        vm.lua()
            .globals()
            .set(
                "image",
                super::super::lua_image::create_scripted_image(
                    vm.lua(),
                    ScriptedImage::from_render_image(image),
                )
                .unwrap(),
            )
            .unwrap();
        let instances: AnyUserData = vm
            .eval(
                r#"
            instances = MeshInstances()
            instances:resize(2)
            instances:set(0, Mat2D.withTranslation(10, 20))
            instances:set(1, Mat2D.identity(), 0.5, 0.25, Vector.xy(0.2, 0.3), Vector.xy(0.4, 0.6))
            return instances
        "#,
            )
            .unwrap();
        {
            let instances = instances.borrow::<ScriptedImageMeshInstances>().unwrap();
            let data = instances.instances.borrow();
            // set/resize affect staging only; the renderer still has the
            // constructor's empty instance array until the first draw.
            assert_eq!(data.count(), 0);
            assert_eq!(data.edit_count(), 0);
        }
        let table: Table = vm.eval(r#"
            return {draw = function(self, renderer)
                local pts, uv, idx = VertexBuffer(), VertexBuffer(), TriangleBuffer()
                pts:add(Vector.xy(0,0), Vector.xy(1,0), Vector.xy(1,1))
                uv:add(Vector.xy(0,0), Vector.xy(1,0), Vector.xy(1,1))
                idx:add(0,1,2)
                renderer:drawImageMeshInstanced(image, ImageSampler("clamp","clamp","bilinear"), pts,uv,idx,instances)
            end}
        "#).unwrap();
        let mut renderer = factory.borrow().make_renderer();
        vm.renderer_bindings
            .call_draw(&table, &mut factory, &mut renderer, None)
            .unwrap();
        {
            let instances = instances.borrow::<ScriptedImageMeshInstances>().unwrap();
            let data = instances.instances.borrow();
            assert_eq!(data.count(), 2);
            assert_eq!(data.instance_data()[0].opacity, 1.0);
            assert_eq!(data.instance_data()[0].uv_scale, [1.0, 1.0]);
            assert_eq!(data.instance_data()[1].uv_translate, [0.2, 0.3]);
            assert_eq!(data.instance_data()[1].additiveness, 0.25);
            assert_eq!(data.edit_count(), 1);
        }
        let stream = factory.borrow().stream();
        assert_eq!(stream.matches("drawImageMeshInstanced ").count(), 1);
        assert!(!stream.contains("drawImageMesh "));
        assert!(stream.contains(
            "transform=[1,0,0,1,10,20],uvTranslate=[0,0],uvScale=[1,1],opacity=1,additiveness=0"
        ));
    }

    #[test]
    fn nested_renderer_scope_reborrows_without_unlocking_its_parent() {
        let factory = RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let vm = ScriptVm::new();
        let lua = vm.lua();
        let (outer, mut outer_scope) = ScriptedRenderer::create_call_scoped_userdata(
            lua,
            &mut renderer,
            vm.renderer_bindings.clone(),
        )
        .unwrap();
        let outer = outer.borrow::<ScriptedRenderer>().unwrap();
        let mut nested_token = 0;
        outer
            .with_renderer_mut(Some(&mut outer_scope), |renderer| {
                renderer.save();
                {
                    let mut nested = RendererScope::new(renderer);
                    nested_token = nested.token;
                    let renderer = nested.renderer(nested_token).unwrap();
                    renderer.save();
                    // The parent's userdata is held by this host call.
                    let error = outer.with_renderer_mut(None, |_| Ok(())).unwrap_err();
                    assert!(
                        error.to_string().contains("already mutably borrowed"),
                        "{error}"
                    );
                    renderer.restore();
                }
                renderer.restore();
                Ok(())
            })
            .unwrap();
        assert!(outer_scope.renderer(nested_token).is_none());
        assert!(outer.end(Some(&mut outer_scope)));
        assert!(
            outer
                .with_renderer_mut(Some(&mut outer_scope), |_| Ok(()))
                .is_err()
        );
        drop(outer);
        drop(outer_scope);
        assert_eq!(
            factory.stream(),
            "rive-golden-stream-v1\nsave\nsave\nrestore\nrestore\n"
        );
    }

    #[test]
    fn scripted_renderer_keeps_callback_lifetime_state_inline() {
        fn assert_field_type<T: 'static>(
            _field: impl Fn(&ScriptedRenderer) -> &T,
            expected: std::any::TypeId,
        ) {
            assert_eq!(std::any::TypeId::of::<T>(), expected);
        }

        assert_field_type(
            |renderer| &renderer.target,
            std::any::TypeId::of::<RefCell<Option<RendererTarget>>>(),
        );
        assert_field_type(
            |renderer| &renderer.save_count,
            std::any::TypeId::of::<Cell<usize>>(),
        );
    }

    #[test]
    fn retained_scripted_renderer_is_invalid_after_balanced_callback_cleanup() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let table: Table = vm
            .eval(
                r#"
                return {
                    draw = function(self, renderer)
                        renderer:save()
                        retainedRenderer = renderer
                    end,
                }
                "#,
            )
            .unwrap();
        let mut instance = vm.script_instance_from_table(table);
        let mut renderer = factory.borrow().make_renderer();

        instance
            .call_draw(&mut factory, &mut renderer, &mut NoopScriptHost)
            .unwrap();

        assert!(factory.borrow().stream().contains("save\nrestore\n"));
        let (valid, error): (bool, String) = vm
            .eval(
                "local ok, err = pcall(function() retainedRenderer:save() end); \
                 return ok, tostring(err)",
            )
            .unwrap();
        assert!(!valid);
        assert!(error.contains("Renderer is no longer valid"), "{error}");
    }

    #[test]
    fn a_draw_reaches_its_renderer_through_guarded_calls_print_and_gradient_stops() {
        // `pcall`, `xpcall` and `coroutine.resume` are host guards that call
        // the originals from Rust, `print` runs `tostring` from Rust, and
        // `Gradient.linear` reads its stops from Rust: each passes on the
        // draw call's loan.
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let table: Table = vm
            .eval(
                r#"
                return {
                    draw = function(self, renderer)
                        assert(pcall(function() renderer:save() end))
                        assert(xpcall(function() renderer:save() end, function(e) return e end))
                        assert(pcall(function() error("boom") end) == false)
                        assert(xpcall(function() error("boom") end, function()
                            renderer:restore()
                            return "handled"
                        end) == false)
                        assert(coroutine.resume(coroutine.create(function()
                            renderer:restore()
                        end)))
                        print(setmetatable({}, {__tostring = function()
                            renderer:save()
                            renderer:restore()
                            return "drawn"
                        end}))
                        Gradient.linear(Vector.xy(), Vector.xy(10, 0), {
                            setmetatable({}, {__index = function(_, key)
                                if key == "position" then renderer:save() return 0 end
                                renderer:restore()
                                return Color.rgba(0, 0, 0, 255)
                            end}),
                        })
                    end,
                }
                "#,
            )
            .unwrap();
        let mut instance = vm.script_instance_from_table(table);
        let mut renderer = factory.borrow().make_renderer();
        instance
            .call_draw(&mut factory, &mut renderer, &mut NoopScriptHost)
            .unwrap();
        assert!(
            factory
                .borrow()
                .stream()
                .contains("save\nsave\nrestore\nrestore\nsave\nrestore\nsave\nrestore\n"),
            "{}",
            factory.borrow().stream()
        );
    }

    #[test]
    fn instance_factory_override_draws_without_rebinding_vm_allocations() {
        let vm = ScriptVm::new();
        let mut imported_factory = PersistentFactory::new(RecordingFactory::new());
        let mut instance_factory = PersistentFactory::new(RecordingFactory::new());
        vm.install_render_factory(&mut imported_factory).unwrap();
        vm.install_rive_globals().unwrap();
        let table: Table = vm
            .eval(
                r#"
            return {draw = function(self, renderer)
                renderer:drawPath(Path.new(), Paint.new())
                retainedRenderer = renderer
            end}
        "#,
            )
            .unwrap();
        let mut instance = vm.script_instance_from_table(table);
        let mut renderer = instance_factory.borrow().make_renderer();

        instance
            .call_draw(&mut instance_factory, &mut renderer, &mut NoopScriptHost)
            .unwrap();

        let imported_stream = imported_factory.borrow().stream();
        let instance_stream = instance_factory.borrow().stream();
        assert!(imported_stream.contains("makeRenderPaint "));
        assert!(!imported_stream.contains("drawPath "));
        assert!(instance_stream.contains("drawPath "));
        assert!(!instance_stream.contains("makeRenderPaint "));
        vm.renderer_bindings
            .verify_render_context(&mut imported_factory)
            .unwrap();
        assert!(
            !vm.eval::<bool>("return pcall(function() retainedRenderer:save() end)")
                .unwrap()
        );
    }

    #[test]
    fn scripted_renderer_end_reports_an_unbalanced_save_stack() {
        const SOURCE: &str = "function render(renderer:Renderer):()\n\
  local path:Path = Path.new()\n\
  local paint:Paint = Paint.new()\n\
  renderer:save()\n\
  renderer:drawPath(path, paint)\n\
  renderer:save()\n\
end\n";

        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        vm.lua()
            .load(SOURCE)
            .set_name("test_source")
            .exec()
            .unwrap();
        let table: Table = vm
            .eval("return { draw = function(self, renderer) return render(renderer) end }")
            .unwrap();
        let mut renderer = factory.borrow().make_renderer();

        let balanced = vm
            .renderer_bindings
            .call_draw_with_balance(&table, &mut factory, &mut renderer, None)
            .unwrap();

        assert!(!balanced);
        let stream = factory.borrow().stream();
        let renderer_actions: Vec<_> = stream
            .lines()
            .filter_map(|line| match line {
                "save" | "restore" => Some(line),
                line if line.starts_with("drawPath ") => Some("drawPath"),
                _ => None,
            })
            .collect();
        assert_eq!(
            renderer_actions,
            ["save", "drawPath", "save", "restore", "restore"]
        );
    }

    #[test]
    fn a_call_with_a_non_finite_number_draws_nothing_passes_nothing_on_and_names_its_line() {
        // Lines 1 to 14 of the chunk; the report names the line of each call.
        const SOURCE: &str = "function render(renderer:Renderer):()\n\
  local nan = 0 / 0 kept = renderer\n\
  local square = Path.new()\n\
  square:moveTo(Vector.xy(0, 0)) square:lineTo(Vector.xy(10, 0)) square:lineTo(Vector.xy(10, 10)) square:close()\n\
  local broken = Path.new()\n\
  broken:moveTo(Vector.xy(nan, 0)) broken:lineTo(Vector.xy(10, 1 / 0)) broken:close()\n\
  local paint = Paint.new()\n\
  renderer:drawPath(broken, paint)\n\
  renderer:save() renderer:transform(Mat2D.withTranslation(nan, 0)) renderer:drawPath(square, paint) renderer:restore()\n\
  local faded = Paint.with({ gradient = Gradient.linear(Vector.xy(0, 0), Vector.xy(nan, 1), { { position = 0, color = 0xff000000 }, { position = 0.5, color = 0xff000000 }, { position = nan, color = 0xff000000 } }) })\n\
  renderer:drawPath(square, faded)\n\
  renderer:save() renderer:modulateOpacity(nan) renderer:save() renderer:drawPath(square, paint) renderer:restore() renderer:restore()\n\
  renderer:drawPath(square, paint)\n\
end\n";

        let vm = ScriptVm::new();
        let warnings = Rc::new(RefCell::new(Vec::<String>::new()));
        let sink = Rc::clone(&warnings);
        vm.set_log_sink(move |_, message| {
            sink.borrow_mut()
                .push(String::from_utf8_lossy(message).into_owned())
        });
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        vm.lua()
            .load(SOURCE)
            .set_name("spread.luau")
            .exec()
            .unwrap();
        let table: Table = vm
            .eval("return { draw = function(self, renderer) return render(renderer) end }")
            .unwrap();
        for _ in 0..2 {
            let mut renderer = factory.borrow().make_renderer();
            let balanced = vm
                .renderer_bindings
                .call_draw_with_balance(&table, &mut factory, &mut renderer, None)
                .unwrap();
            assert!(balanced);
        }

        let stream = factory.borrow().stream();
        let lower = stream.to_lowercase();
        assert!(!lower.contains("nan") && !lower.contains("inf"), "{stream}");
        // This script's only clips are the ones of no area a non-finite number
        // leaves: a draw under one shows nothing.
        let mut hidden = vec![false];
        let mut shown = 0;
        for line in stream.lines() {
            match line.split(' ').next().unwrap_or_default() {
                "save" => hidden.push(*hidden.last().unwrap()),
                "restore" => {
                    hidden.pop();
                }
                "clipPath" => *hidden.last_mut().unwrap() = true,
                "drawPath" if !hidden.last().unwrap() => shown += 1,
                _ => {}
            }
        }
        // Per frame: the square with the transparent gradient, and the last.
        assert_eq!(shown, 4, "{stream}");
        let gradients: Vec<&str> = stream
            .lines()
            .filter(|line| line.to_lowercase().contains("lineargradient"))
            .collect();
        assert!(
            !gradients.is_empty()
                && gradients.iter().all(|line| line.ends_with(
                    "start=(0,0) end=(1,0) stops=[{color=0x00000000,stop=0},{color=0x00000000,stop=1}]"
                )),
            "a gradient with a number that is not finite is a valid transparent one: {gradients:#?}"
        );
        assert!(
            !stream
                .lines()
                .any(|line| line.starts_with("transform ") || line.starts_with("modulateOpacity ")),
            "{stream}"
        );
        assert_eq!(
            stream.lines().filter(|line| *line == "save").count(),
            stream.lines().filter(|line| *line == "restore").count(),
        );

        let warnings = warnings.borrow();
        let expected = [
            (
                "spread.luau:8: renderer:drawPath drew nothing: the path's point (NaN, 0)",
                "drawPath",
            ),
            (
                "spread.luau:9: renderer:transform drew nothing: the matrix [1, 0, 0, 1, NaN, 0]",
                "transform",
            ),
            (
                "spread.luau:10: Gradient.linear draws nothing: its to (NaN)",
                "gradient",
            ),
            (
                "spread.luau:12: renderer:modulateOpacity drew nothing: the opacity (NaN)",
                "opacity",
            ),
        ];
        assert_eq!(
            warnings.len(),
            expected.len(),
            "one line per call site, not per frame: {warnings:#?}"
        );
        for ((prefix, name), warning) in expected.iter().zip(warnings.iter()) {
            assert!(warning.starts_with(prefix), "{name}: {warning}");
            assert!(warning.contains("is not a finite number"), "{warning}");
        }

        // A renderer kept past its draw is refused, as for a finite number.
        let refused: bool = vm
            .eval("return not (pcall(function() kept:modulateOpacity(0 / 0) end))")
            .unwrap();
        assert!(refused);
    }

    #[test]
    fn a_paint_keeps_its_last_finite_number_and_the_log_names_the_line() {
        let vm = ScriptVm::new();
        let warnings = Rc::new(RefCell::new(Vec::<String>::new()));
        let sink = Rc::clone(&warnings);
        vm.set_log_sink(move |_, message| {
            sink.borrow_mut()
                .push(String::from_utf8_lossy(message).into_owned())
        });
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        vm.lua()
            .load(
                "paint = Paint.with({ color = 0xff3366cc, thickness = 2, feather = 3 })\n\
                 paint.thickness = 0 / 0\n\
                 paint.feather = 1 / 0\n\
                 paint.gradientTransform = Mat2D.withTranslation(0 / 0, 0)\n\
                 made = Paint.with({ thickness = 0 / 0 })\n",
            )
            .set_name("paint.luau")
            .exec()
            .unwrap();
        let (thickness, feather, color): (f32, f32, u32) = vm
            .eval("return paint.thickness, paint.feather, paint.color")
            .unwrap();
        assert_eq!((thickness, feather, color), (2.0, 3.0, 0xff3366cc));
        let default_thickness: f32 = vm.eval("return made.thickness").unwrap();
        assert_eq!(default_thickness, 1.0);
        let warnings = warnings.borrow();
        for (index, prefix) in [
            "paint.luau:2: paint.thickness was ignored: NaN",
            "paint.luau:3: paint.feather was ignored: inf",
            "paint.luau:4: paint.gradientTransform was ignored: the matrix [1, 0, 0, 1, NaN, 0]",
            "paint.luau:5: paint.thickness was ignored: NaN",
        ]
        .iter()
        .enumerate()
        {
            assert!(warnings[index].starts_with(prefix), "{:#?}", *warnings);
        }
    }

    #[test]
    fn factory_image_mesh_allocates_resets_and_draws_exact_buffers() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let image = factory
            .borrow_mut()
            .decode_image(&[1, 2, 3, 4])
            .expect("recording image");
        vm.lua()
            .globals()
            .set(
                "image",
                super::super::lua_image::create_scripted_image(
                    vm.lua(),
                    ScriptedImage::from_render_image(image),
                )
                .unwrap(),
            )
            .unwrap();

        let table: Table = vm
            .eval(
                r#"
                return {
                    draw = function(self, renderer)
                        local vertices = VertexBuffer()
                        vertices:add(Vector.xy(99, 99))
                        vertices:reset()
                        vertices:add(Vector.xy(0, 0), Vector.xy(10, 0), Vector.xy(10, 10))
                        local uvs = VertexBuffer()
                        uvs:add(Vector.xy(0, 0), Vector.xy(1, 0), Vector.xy(1, 1))
                        local indices = TriangleBuffer()
                        indices:add(2, 1, 0)
                        renderer:drawImageMesh(
                            image,
                            ImageSampler("repeat", "mirror", "nearest"),
                            vertices,
                            uvs,
                            indices,
                            "multiply",
                            0.25)
                    end,
                }
                "#,
            )
            .unwrap();
        let mut instance = vm.script_instance_from_table(table);
        let mut renderer = factory.borrow().make_renderer();
        instance
            .call_draw(&mut factory, &mut renderer, &mut NoopScriptHost)
            .unwrap();

        let stream = factory.borrow().stream();
        assert!(
            stream.contains("makeRenderBuffer id=1 type=1 flags=1 size=24"),
            "{stream}"
        );
        assert!(
            stream.contains("makeRenderBuffer id=2 type=1 flags=1 size=24"),
            "{stream}"
        );
        assert!(
            stream.contains("makeRenderBuffer id=3 type=0 flags=1 size=6"),
            "{stream}"
        );
        assert!(
            stream.contains("drawImageMesh image=1 sampler={wrapX=1,wrapY=2,filter=1,key=16} vertices=1 uvs=2 indices=3 vertexCount=3 indexCount=3 blendMode=24 opacity=0.25"),
            "{stream}"
        );
    }

    #[test]
    fn image_mesh_rejects_out_of_bounds_triangles_before_factory_allocation() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let image = factory.borrow_mut().decode_image(&[1]).unwrap();
        vm.lua()
            .globals()
            .set(
                "image",
                super::super::lua_image::create_scripted_image(
                    vm.lua(),
                    ScriptedImage::from_render_image(image),
                )
                .unwrap(),
            )
            .unwrap();
        let table: Table = vm
            .eval(
                r#"
                return { draw = function(self, renderer)
                    local vertices = VertexBuffer()
                    vertices:add(Vector.xy(0, 0))
                    local uvs = VertexBuffer()
                    uvs:add(Vector.xy(0, 0))
                    local indices = TriangleBuffer()
                    indices:add(0, 1, 0)
                    renderer:drawImageMesh(image, ImageSampler("clamp", "clamp", "bilinear"), vertices, uvs, indices, "srcOver", 1)
                end }
                "#,
            )
            .unwrap();
        let mut renderer = factory.borrow().make_renderer();
        // The approved host bounds guard rejects the Lua binding call before
        // allocation. ScriptedDrawable's outer protected call contains an
        // ordinary Lua error, so observe the binding error at this boundary.
        let error = vm
            .renderer_bindings
            .call_draw(&table, &mut factory, &mut renderer, None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("triangle index 1 exceeds vertex buffer bounds 1"),
            "{error}"
        );
        assert!(!factory.borrow().stream().contains("makeRenderBuffer"));

        // Pinned ScriptedDrawable::draw discards the protected-call error and
        // still balances the renderer; that must not bypass the host guard.
        let mut instance = vm.script_instance_from_table(table);
        instance
            .call_draw(&mut factory, &mut renderer, &mut NoopScriptHost)
            .expect("ordinary Lua draw errors are contained");
        let stream = factory.borrow().stream();
        assert!(!stream.contains("makeRenderBuffer"));
        assert!(!stream.contains("drawImageMesh"));
    }
}
