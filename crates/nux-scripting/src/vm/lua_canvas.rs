//! Direct owner for the 2D `ScriptedCanvas` portion of pinned
//! `src/lua/renderer/lua_gpu.cpp`.

use std::cell::RefCell;
use std::rc::Rc;

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{AnyUserData, Error, Lua, Result, with_lent_vm_result};
use nux_render_api::{
    BlendMode, DeferredCanvasHostHandle, Factory, ImageSampler, Mat2D, PersistentFactoryContext,
    RenderBuffer, RenderCanvasError, RenderCanvasFrame, RenderCanvasHandle, RenderImage,
    RenderPaint, RenderPath, Renderer,
};

use super::lua_image::ScriptedImage;
use super::lua_renderer::ScriptedRenderer;
use super::lua_renderer_library::RendererBindings;
use super::userdata_tags::{
    self, HostFn, borrow_tagged, borrow_tagged_mut, check_tagged_userdata, get_arg,
    install_methods_and_meta_tag, push_cached_method,
};
use crate::gpu_canvas::ore::{GpuCharge, canvas_bytes, charge_gpu_bytes_vm, check_gpu_size};

const CANVAS_METHODS_KEY: &str = "nuxie.canvas.methods";

struct CanvasTagInstalled;

fn ensure_canvas_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<CanvasTagInstalled>().is_some() {
        return Ok(());
    }
    install_methods_and_meta_tag(
        vm,
        userdata_tags::CANVAS,
        CANVAS_METHODS_KEY,
        &[
            ("resize", canvas_resize as HostFn),
            ("beginFrame", canvas_begin_frame),
            ("endFrame", canvas_end_frame),
        ],
        &[
            ("__index", canvas_index as HostFn),
            ("__namecall", canvas_namecall),
        ],
    )?;
    vm.set_app_data(CanvasTagInstalled);
    Ok(())
}

pub(crate) struct ScriptedCanvas {
    bindings: RendererBindings,
    canvas: Option<RenderCanvasHandle>,
    render_context: Option<PersistentFactoryContext>,
    pending_width: u32,
    pending_height: u32,
    image: Option<vm::AnyUserData>,
    /// [`canvas_bytes`] of the backing, shared with its image.
    charge: Option<GpuCharge>,
    frame: Option<OpenFrame>,
    frame_busy: bool,
    backing_busy: bool,
    renderer: Option<Rc<RefCell<ScriptedRenderer>>>,
}

struct FrameBusyGuard(Rc<RefCell<ScriptedCanvas>>);

impl Drop for FrameBusyGuard {
    fn drop(&mut self) {
        if let Ok(mut canvas) = self.0.try_borrow_mut() {
            canvas.frame_busy = false;
        }
    }
}

struct BackingBusyGuard(Rc<RefCell<ScriptedCanvas>>);

impl Drop for BackingBusyGuard {
    fn drop(&mut self) {
        if let Ok(mut canvas) = self.0.try_borrow_mut() {
            canvas.backing_busy = false;
        }
    }
}

/// A frame between `beginFrame` and `endFrame`.
enum OpenFrame {
    /// The frame the `Renderer` userdata draws into.
    Drawing(Rc<RefCell<Box<dyn RenderCanvasFrame>>>),
    /// A deferred host's content pass that came back without a renderer.
    /// Its `Renderer` userdata has no target, so every call on it is the
    /// binding's ordinary "no longer valid" error; ending the frame still
    /// ends the host's content pass.
    WithoutRenderer {
        host: DeferredCanvasHostHandle,
        canvas: RenderCanvasHandle,
    },
}

impl OpenFrame {
    fn drawing(frame: Box<dyn RenderCanvasFrame>) -> Self {
        OpenFrame::Drawing(Rc::new(RefCell::new(frame)))
    }

    /// What the frame's `Renderer` userdata draws into, if anything.
    fn drawing_target(&self) -> Option<Rc<RefCell<Box<dyn RenderCanvasFrame>>>> {
        match self {
            OpenFrame::Drawing(frame) => Some(Rc::clone(frame)),
            OpenFrame::WithoutRenderer { .. } => None,
        }
    }

    fn finish(self) -> Result<()> {
        match self {
            OpenFrame::Drawing(frame) => Rc::try_unwrap(frame)
                .map_err(|_| {
                    crate::luau::Error::runtime("Canvas frame retained after renderer invalidation")
                })?
                .into_inner()
                .finish()
                .map_err(|error| crate::luau::Error::runtime(error.to_string())),
            OpenFrame::WithoutRenderer { host, canvas } => {
                crate::SafeRefCell::safe_borrow_mut(&*host)?.end_canvas_content(&canvas);
                Ok(())
            }
        }
    }
}

/// A new backing canvas, the `Image` userdata that shows it, and its
/// charge, made before the canvas is allocated.
fn new_backing_vm(
    vm: &mut vm::Vm,
    bindings: &RendererBindings,
    context: &mut PersistentFactoryContext,
    width: u32,
    height: u32,
    caller: &str,
) -> std::result::Result<(RenderCanvasHandle, vm::AnyUserData, GpuCharge), HostError> {
    let charge = charge_gpu_bytes_vm(vm, canvas_bytes(width, height)).map_err(Error::into_host)?;
    let canvas = with_lent_vm_result(vm, || {
        allocate_script_render_canvas(bindings, context, width, height).map_err(|_| {
            Error::runtime(format!("{caller} failed to create RenderCanvas")).into_host()
        })
    })?;
    let scripted_image = with_lent_vm_result(vm, || {
        ScriptedImage::from_render_canvas(Rc::clone(&canvas), Some(Rc::clone(&charge)))
            .map_err(Error::into_host)
    });
    let scripted_image = match scripted_image {
        Ok(image) => image,
        Err(err) => {
            let _ = with_lent_vm_result(vm, move || {
                drop(canvas);
                Ok(())
            });
            return Err(err);
        }
    };
    let image = match super::lua_image::create_scripted_image_vm(vm, scripted_image) {
        Ok(image) => image,
        Err(err) => {
            let _ = with_lent_vm_result(vm, move || {
                drop(canvas);
                Ok(())
            });
            return Err(err);
        }
    };
    Ok((canvas, image, charge))
}

impl ScriptedCanvas {
    pub(super) fn create(
        lua: &Lua,
        bindings: RendererBindings,
        width: u32,
        height: u32,
    ) -> Result<AnyUserData> {
        lua.with_vm(|vm| ensure_canvas_tag(vm).map_err(Error::from))?;
        let render_context = bindings.render_context();
        let mut canvas = Self {
            bindings,
            canvas: None,
            render_context,
            pending_width: 0,
            pending_height: 0,
            image: None,
            charge: None,
            frame: None,
            frame_busy: false,
            backing_busy: false,
            renderer: None,
        };
        if width != 0 && height != 0 {
            check_gpu_size("context:canvas()", width, height, 1)?;
            if let Some(context) = canvas.render_context.as_mut() {
                let charge =
                    crate::gpu_canvas::ore::charge_gpu_bytes(lua, canvas_bytes(width, height))?;
                let render_canvas =
                    allocate_script_render_canvas(&canvas.bindings, context, width, height)
                        .map_err(|_| {
                            Error::runtime("context:canvas() failed to create RenderCanvas")
                        })?;
                let image = super::lua_image::create_scripted_image(
                    lua,
                    ScriptedImage::from_render_canvas(
                        Rc::clone(&render_canvas),
                        Some(Rc::clone(&charge)),
                    )?,
                )?
                .raw()
                .clone();
                canvas.set_backing((render_canvas, image, charge));
            } else {
                if canvas.bindings.deferred_canvas_host().is_none() {
                    return Err(Error::runtime(
                        "context:canvas() requires a RenderContext — call setRenderContext() first",
                    ));
                }
                canvas.pending_width = width;
                canvas.pending_height = height;
            }
        }
        lua.create_tagged_userdata(canvas, userdata_tags::CANVAS)
    }

    fn set_backing(
        &mut self,
        (canvas, image, charge): (RenderCanvasHandle, vm::AnyUserData, GpuCharge),
    ) {
        self.image = Some(image);
        self.charge = Some(charge);
        self.canvas = Some(canvas);
        self.pending_width = 0;
        self.pending_height = 0;
    }

    /// Ends `frame`, the one this canvas held open (taken out of
    /// `self.frame` by the caller).
    fn end_frame(&mut self, cell: &Rc<RefCell<Self>>, frame: OpenFrame) -> Result<()> {
        self.bindings.unregister_open_canvas_frame(cell);
        self.end_renderer();
        frame.finish()
    }

    fn end_renderer(&mut self) {
        if let Some(renderer) = self.renderer.take()
            && let Ok(renderer) = renderer.try_borrow()
        {
            renderer.end(None);
        }
    }
}

fn acquire_backing_busy(
    cell: &Rc<RefCell<ScriptedCanvas>>,
) -> std::result::Result<BackingBusyGuard, HostError> {
    let mut this = borrow_tagged_mut(cell, "Canvas")?;
    if this.backing_busy {
        return Err(Error::runtime("Canvas is in use").into_host());
    }
    this.backing_busy = true;
    Ok(BackingBusyGuard(Rc::clone(cell)))
}

fn satisfy_pending_locked_vm(
    vm: &mut vm::Vm,
    cell: &Rc<RefCell<ScriptedCanvas>>,
) -> std::result::Result<(), HostError> {
    let (bindings, pending_width, pending_height) = {
        let this = borrow_tagged(cell, "Canvas")?;
        if this.pending_width == 0
            || this.pending_height == 0
            || this.frame.is_some()
            || this.frame_busy
        {
            return Ok(());
        }
        (
            this.bindings.clone(),
            this.pending_width,
            this.pending_height,
        )
    };
    let Some(mut context) = with_lent_vm_result(vm, || Ok(bindings.render_context()))? else {
        return Ok(());
    };
    let backing = new_backing_vm(
        vm,
        &bindings,
        &mut context,
        pending_width,
        pending_height,
        "Canvas:resize()",
    )?;
    let old_canvas = {
        let mut this = borrow_tagged_mut(cell, "Canvas")?;
        if this.pending_width == pending_width
            && this.pending_height == pending_height
            && this.frame.is_none()
            && !this.frame_busy
        {
            let old = this.canvas.take();
            this.render_context = Some(context);
            this.set_backing(backing);
            old
        } else {
            drop(this);
            with_lent_vm_result(vm, move || {
                drop(backing);
                Ok(())
            })?;
            return Ok(());
        }
    };
    if let Some(old_canvas) = old_canvas {
        with_lent_vm_result(vm, move || {
            drop(old_canvas);
            Ok(())
        })?;
    }
    Ok(())
}

fn satisfy_pending_vm(
    vm: &mut vm::Vm,
    cell: &Rc<RefCell<ScriptedCanvas>>,
) -> std::result::Result<(), HostError> {
    let _backing_guard = acquire_backing_busy(cell)?;
    satisfy_pending_locked_vm(vm, cell)
}

/// `allocScriptRenderCanvas`: the deferred host owns canvas retirement.
pub(crate) fn allocate_script_render_canvas(
    bindings: &RendererBindings,
    context: &mut PersistentFactoryContext,
    width: u32,
    height: u32,
) -> std::result::Result<RenderCanvasHandle, RenderCanvasError> {
    if let Some(host) = bindings.deferred_canvas_host() {
        return host
            .try_borrow_mut()
            .map_err(|_| RenderCanvasError::new("deferred host is already borrowed"))?
            .make_content_canvas(width, height)
            .ok_or_else(|| RenderCanvasError::new("deferred host could not create RenderCanvas"));
    }
    let canvas = if bindings.render_context_is_late_bound() {
        context.make_deferred_render_canvas(width, height)
    } else {
        context.make_render_canvas(width, height)
    }?;
    Ok(Rc::new(RefCell::new(canvas)))
}

/// Called after every protected call, including a script error.
pub(crate) fn close_orphan_canvas_frames(bindings: &RendererBindings, token: u64) -> Result<bool> {
    let frames = bindings.take_open_canvas_frames_from(token);
    let had_orphans = !frames.is_empty();
    for cell in frames {
        let mut canvas = crate::SafeRefCell::safe_borrow_mut(&cell)?;
        if let Some(frame) = canvas.frame.take() {
            canvas.end_frame(&cell, frame)?;
        }
    }
    Ok(had_orphans)
}

struct DeferredCanvasFrame {
    host: DeferredCanvasHostHandle,
    canvas: RenderCanvasHandle,
    renderer: Box<dyn Renderer>,
}

impl RenderCanvasFrame for DeferredCanvasFrame {
    fn renderer(&mut self) -> &mut dyn Renderer {
        self
    }
    fn finish(self: Box<Self>) -> std::result::Result<(), RenderCanvasError> {
        self.host
            .try_borrow_mut()
            .map_err(|_| RenderCanvasError::new("deferred host is already borrowed"))?
            .end_canvas_content(&self.canvas);
        Ok(())
    }
}

impl DeferredCanvasFrame {
    fn target(&mut self) -> &mut dyn Renderer {
        &mut *self.renderer
    }
}

impl Renderer for DeferredCanvasFrame {
    fn apply_layer_mask(
        &mut self,
        mask: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        mode: nux_render_api::LayerMaskMode,
    ) {
        self.target().apply_layer_mask(mask, sampler, mode);
    }
    fn draw_image_mesh_instanced(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uv: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        instances: Option<&nux_render_api::ImageMeshInstancesHandle>,
    ) {
        self.target().draw_image_mesh_instanced(
            image,
            sampler,
            vertices,
            uv,
            indices,
            vertex_count,
            index_count,
            instances,
        );
    }
    fn save(&mut self) {
        self.target().save();
    }
    fn restore(&mut self) {
        self.target().restore();
    }
    fn transform(&mut self, transform: Mat2D) {
        self.target().transform(transform);
    }
    fn draw_path(&mut self, path: &dyn RenderPath, paint: &dyn RenderPaint) {
        self.target().draw_path(path, paint);
    }
    fn clip_path(&mut self, path: &dyn RenderPath) {
        self.target().clip_path(path);
    }
    fn clip_stroke(&mut self, path: &dyn RenderPath, params: &nux_render_api::StrokeParams) {
        self.target().clip_stroke(path, params);
    }
    fn draw_image(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend: BlendMode,
        opacity: f32,
    ) {
        self.target().draw_image(image, sampler, blend, opacity);
    }

    fn draw_image_with_additiveness(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend: BlendMode,
        opacity: f32,
        additiveness: f32,
    ) {
        self.target()
            .draw_image_with_additiveness(image, sampler, blend, opacity, additiveness);
    }
    fn draw_image_mesh(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uv: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend: BlendMode,
        opacity: f32,
    ) {
        self.target().draw_image_mesh(
            image,
            sampler,
            vertices,
            uv,
            indices,
            vertex_count,
            index_count,
            blend,
            opacity,
        );
    }

    fn draw_image_mesh_with_additiveness(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uv: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend: BlendMode,
        opacity: f32,
        additiveness: f32,
    ) {
        self.target().draw_image_mesh_with_additiveness(
            image,
            sampler,
            vertices,
            uv,
            indices,
            vertex_count,
            index_count,
            blend,
            opacity,
            additiveness,
        );
    }
    fn modulate_opacity(&mut self, opacity: f32) {
        self.target().modulate_opacity(opacity);
    }

    fn modulate_color(&mut self, color: u32, replace: bool) {
        self.target().modulate_color(color, replace);
    }
    // Upstream hands the host's recorder to the scripted renderer directly,
    // so its transform and opacity queries answer through this frame.
    fn current_transform(&self) -> Option<Mat2D> {
        self.renderer.current_transform()
    }
    fn current_modulated_opacity(&self) -> Option<f32> {
        self.renderer.current_modulated_opacity()
    }
}

impl Drop for ScriptedCanvas {
    fn drop(&mut self) {
        // Pinned destructor invalidates/deletes an un-ended renderer but does
        // not submit the frame.
        self.end_renderer();
        self.frame.take();
    }
}

fn check_canvas(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedCanvas>>, HostError> {
    check_tagged_userdata::<ScriptedCanvas>(ctx, 1, userdata_tags::CANVAS, "Canvas")
}

fn canvas_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"resize" => canvas_resize(ctx),
        b"beginFrame" => canvas_begin_frame(ctx),
        b"endFrame" => canvas_end_frame(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of Canvas",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn canvas_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_canvas(ctx)?;
    let key = ctx.value(2)?;
    let Some(bytes) = userdata_tags::short_key_bytes(ctx, &key, b"height".len())? else {
        return push_cached_method(ctx, CANVAS_METHODS_KEY, key);
    };
    match bytes.as_slice() {
        b"image" => {
            satisfy_pending_vm(ctx, &cell)?;
            let image = borrow_tagged(&cell, "Canvas")?.image.clone();
            match image {
                Some(image) => ctx.push(image)?,
                None => ctx.push(vm::Value::Nil)?,
            }
            Ok(1)
        }
        b"width" => {
            let _backing_guard = acquire_backing_busy(&cell)?;
            satisfy_pending_locked_vm(ctx, &cell)?;
            let (canvas, pending_width) = {
                let this = borrow_tagged(&cell, "Canvas")?;
                (this.canvas.clone(), this.pending_width)
            };
            let width = match canvas {
                Some(canvas) => with_lent_vm_result(ctx, || {
                    Ok(crate::SafeRefCell::safe_borrow(&*canvas)
                        .map_err(Error::into_host)?
                        .width())
                })?,
                None => pending_width,
            };
            ctx.push(f64::from(width))?;
            Ok(1)
        }
        b"height" => {
            let _backing_guard = acquire_backing_busy(&cell)?;
            satisfy_pending_locked_vm(ctx, &cell)?;
            let (canvas, pending_height) = {
                let this = borrow_tagged(&cell, "Canvas")?;
                (this.canvas.clone(), this.pending_height)
            };
            let height = match canvas {
                Some(canvas) => with_lent_vm_result(ctx, || {
                    Ok(crate::SafeRefCell::safe_borrow(&*canvas)
                        .map_err(Error::into_host)?
                        .height())
                })?,
                None => pending_height,
            };
            ctx.push(f64::from(height))?;
            Ok(1)
        }
        _ => push_cached_method(ctx, CANVAS_METHODS_KEY, key),
    }
}

fn canvas_resize(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_canvas(ctx)?;
    let width = get_arg::<u32>(ctx, 2)?;
    let height = get_arg::<u32>(ctx, 3)?;
    let _backing_guard = acquire_backing_busy(&cell)?;
    let existing = {
        let mut this = borrow_tagged_mut(&cell, "Canvas")?;
        if this.frame.is_some() || this.frame_busy {
            return Err(
                Error::runtime("Canvas:resize() called during an active frame").into_host(),
            );
        }
        if width == 0 || height == 0 {
            this.image = None;
            let old_canvas = this.canvas.take();
            this.charge = None;
            this.pending_width = 0;
            this.pending_height = 0;
            drop(this);
            if let Some(old_canvas) = old_canvas {
                with_lent_vm_result(ctx, move || {
                    drop(old_canvas);
                    Ok(())
                })?;
            }
            return Ok(0);
        }
        this.canvas.clone()
    };
    if let Some(canvas) = existing {
        let same_size = with_lent_vm_result(ctx, || {
            let canvas = crate::SafeRefCell::safe_borrow(&*canvas).map_err(Error::into_host)?;
            Ok(canvas.width() == width && canvas.height() == height)
        })?;
        if same_size {
            return Ok(0);
        }
    }
    check_gpu_size("Canvas:resize()", width, height, 1).map_err(Error::into_host)?;
    {
        let mut this = borrow_tagged_mut(&cell, "Canvas")?;
        if this.frame.is_some() || this.frame_busy {
            return Err(
                Error::runtime("Canvas:resize() called during an active frame").into_host(),
            );
        }
        this.pending_width = width;
        this.pending_height = height;
    }
    satisfy_pending_locked_vm(ctx, &cell)?;
    Ok(0)
}

fn finish_abandoned_frame(vm: &mut vm::Vm, frame: OpenFrame) {
    let _ = with_lent_vm_result(vm, move || {
        let _ = frame.finish();
        Ok(())
    });
}

fn canvas_begin_frame(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_canvas(ctx)?;
    let descriptor = ctx.value(2)?;
    let (vm, loan) = ctx.vm_and_loan();
    let backing_guard = acquire_backing_busy(&cell)?;
    satisfy_pending_locked_vm(vm, &cell)?;
    let bindings = {
        let this = borrow_tagged(&cell, "Canvas")?;
        if this.render_context.is_none() {
            return Err(Error::runtime("Canvas: renderCtx not initialized").into_host());
        }
        this.bindings.clone()
    };
    let can_begin = with_lent_vm_result(vm, || {
        Ok(match bindings.ore_context() {
            Some(context) => {
                let ctx = crate::SafeRefCell::safe_borrow(&*context).map_err(Error::into_host)?;
                ctx.isRecording()
                    || (ctx.supportsDirectScriptPasses()
                        && bindings.canvas_content_host().is_some())
            }
            None => false,
        })
    })?;
    if !can_begin {
        return Err(
            Error::runtime("Canvas:beginFrame() requires the deferred recorder").into_host(),
        );
    }
    // Mark the canvas frame busy before releasing the backing guard, reading
    // frame options, or opening the host pass so neither `Factory::ore()` nor a
    // descriptor `__index` or re-entrant host callback can resize or open/close
    // a frame underneath us.
    let (bindings, canvas, opened_canvas) = {
        let mut this = borrow_tagged_mut(&cell, "Canvas")?;
        if this.frame.is_some() || this.frame_busy {
            return Err(
                Error::runtime("Canvas:beginFrame() called during an active frame").into_host(),
            );
        }
        let canvas = this.canvas.clone().ok_or_else(|| {
            Error::runtime(
                "Canvas:beginFrame() called on a zero-sized canvas; call canvas:resize(w, h) first",
            )
            .into_host()
        })?;
        this.frame_busy = true;
        let opened_canvas = Rc::clone(&canvas);
        (this.bindings.clone(), canvas, opened_canvas)
    };
    let _busy_guard = FrameBusyGuard(Rc::clone(&cell));
    drop(backing_guard);
    let clear_color = match descriptor {
        vm::Value::Table(descriptor) => {
            let value: vm::Value =
                userdata_tags::table_get_lent(&descriptor, vm, loan, "clearColor")?;
            vm.coerce_number(&value)?.unwrap_or(0.0) as u32
        }
        _ => 0,
    };
    // Allocate the renderer userdata before opening the host canvas frame so a
    // VM allocation failure never leaves an unclosed `begin_canvas_content`
    // pass behind.
    let (renderer_ud, renderer_cell) =
        ScriptedRenderer::create_canvas_userdata_vm(vm, None, bindings.clone())?;
    let frame = with_lent_vm_result(vm, || {
        let frame = if let Some(host) = bindings.canvas_content_host() {
            let renderer = crate::SafeRefCell::safe_borrow_mut(&*host)
                .map_err(Error::into_host)?
                .begin_canvas_content(Rc::clone(&canvas), clear_color);
            match renderer {
                Some(renderer) => OpenFrame::drawing(Box::new(DeferredCanvasFrame {
                    host,
                    canvas,
                    renderer,
                })),
                None => OpenFrame::WithoutRenderer { host, canvas },
            }
        } else {
            OpenFrame::drawing(
                crate::SafeRefCell::safe_borrow_mut(&*canvas)
                    .map_err(Error::into_host)?
                    .begin_frame(clear_color)
                    .map_err(|error| Error::runtime(error.to_string()).into_host())?,
            )
        };
        Ok(frame)
    })?;
    if let Err(err) = ctx.push(renderer_ud) {
        finish_abandoned_frame(ctx, frame);
        return Err(err);
    }
    let mut this = match borrow_tagged_mut(&cell, "Canvas") {
        Ok(this)
            if this.frame.is_none()
                && this
                    .canvas
                    .as_ref()
                    .is_some_and(|current| Rc::ptr_eq(current, &opened_canvas)) =>
        {
            this
        }
        Ok(this) => {
            let message = if this.frame.is_some() {
                "Canvas:beginFrame() called during an active frame"
            } else {
                "Canvas backing changed while opening a frame"
            };
            drop(this);
            finish_abandoned_frame(ctx, frame);
            return Err(Error::runtime(message).into_host());
        }
        Err(err) => {
            finish_abandoned_frame(ctx, frame);
            return Err(err);
        }
    };
    let drawing = frame.drawing_target();
    if let Err(err) = borrow_tagged(&renderer_cell, "Renderer")
        .and_then(|renderer| renderer.set_canvas_frame(drawing))
    {
        drop(this);
        finish_abandoned_frame(ctx, frame);
        return Err(err);
    }
    this.frame = Some(frame);
    this.frame_busy = false;
    this.renderer = Some(renderer_cell);
    this.bindings.register_open_canvas_frame(Rc::clone(&cell));
    Ok(1)
}

fn canvas_end_frame(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_canvas(ctx)?;
    let (bindings, frame, renderer) = {
        let mut this = borrow_tagged_mut(&cell, "Canvas")?;
        if this.backing_busy {
            return Err(Error::runtime("Canvas is in use").into_host());
        }
        let Some(frame) = this.frame.take() else {
            return Err(
                Error::runtime("Canvas:endFrame() called without beginFrame()").into_host(),
            );
        };
        this.frame_busy = true;
        let renderer = this.renderer.take();
        (this.bindings.clone(), frame, renderer)
    };
    let _busy_guard = FrameBusyGuard(Rc::clone(&cell));
    bindings.unregister_open_canvas_frame(&cell);
    with_lent_vm_result(ctx, move || {
        if let Some(renderer) = renderer
            && let Ok(renderer) = renderer.try_borrow()
        {
            renderer.end(None);
        }
        frame.finish().map_err(Error::into_host)
    })?;
    Ok(0)
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::*;
    use std::any::Any;
    use std::cell::RefCell;
    use std::rc::Rc;

    use nux_render_api::{
        BlendMode, ColorInt, Factory, FillRule, ImageDecodeError, ImageSampler, Mat2D,
        OreContextHandle, PersistentFactory, RawPath, RecordingFactory, RenderBuffer,
        RenderBufferFlags, RenderBufferType, RenderCanvas, RenderCanvasError, RenderImage,
        RenderPaint, RenderPath, RenderShader, Renderer,
    };

    use crate::vm::ScriptVm;

    #[derive(Clone)]
    struct TestCanvasImage {
        size_state: nux_render_api::RenderImageSizeState,
        identity: Rc<()>,
        width: u32,
        height: u32,
    }

    impl RenderImage for TestCanvasImage {
        fn image_size_state(&self) -> &nux_render_api::RenderImageSizeState {
            &self.size_state
        }

        fn retain_image(&self) -> Rc<dyn RenderImage> {
            Rc::new(self.clone())
        }
        fn image_identity(&self) -> usize {
            Rc::as_ptr(&self.identity) as usize
        }
        fn as_any(&self) -> &dyn Any {
            self
        }

        fn width(&self) -> u32 {
            self.size_state.visible_width(self.width)
        }

        fn height(&self) -> u32 {
            self.size_state.visible_height(self.height)
        }
    }

    struct TestCanvas {
        width: u32,
        height: u32,
        image: Rc<TestCanvasImage>,
        events: Rc<RefCell<Vec<String>>>,
    }

    impl RenderCanvas for TestCanvas {
        fn is_backed(&self) -> bool {
            true
        }
        fn width(&self) -> u32 {
            self.width
        }

        fn height(&self) -> u32 {
            self.height
        }

        fn render_image(&self) -> Rc<dyn RenderImage> {
            self.image.clone()
        }

        fn begin_frame_with_mode(
            &mut self,
            clear_color: ColorInt,
            _mode: nux_render_api::RenderCanvasFrameMode,
        ) -> std::result::Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
            self.events
                .borrow_mut()
                .push(format!("begin:{clear_color:#010x}"));
            Ok(Box::new(TestCanvasFrame {
                events: Rc::clone(&self.events),
            }))
        }
    }

    struct TestCanvasFrame {
        events: Rc<RefCell<Vec<String>>>,
    }

    impl RenderCanvasFrame for TestCanvasFrame {
        fn renderer(&mut self) -> &mut dyn Renderer {
            self
        }

        fn finish(self: Box<Self>) -> std::result::Result<(), RenderCanvasError> {
            self.events.borrow_mut().push("finish".into());
            Ok(())
        }
    }

    impl Renderer for TestCanvasFrame {
        fn save(&mut self) {
            self.events.borrow_mut().push("save".into());
        }

        fn restore(&mut self) {
            self.events.borrow_mut().push("restore".into());
        }

        fn transform(&mut self, _: Mat2D) {}
        fn draw_path(&mut self, _: &dyn RenderPath, _: &dyn RenderPaint) {}
        fn clip_path(&mut self, _: &dyn RenderPath) {}
        fn draw_image(
            &mut self,
            _: Option<&dyn RenderImage>,
            _: ImageSampler,
            _: BlendMode,
            _: f32,
        ) {
        }
        fn draw_image_mesh(
            &mut self,
            _: Option<&dyn RenderImage>,
            _: ImageSampler,
            _: Option<&dyn RenderBuffer>,
            _: Option<&dyn RenderBuffer>,
            _: Option<&dyn RenderBuffer>,
            _: u32,
            _: u32,
            _: BlendMode,
            _: f32,
        ) {
        }
        fn modulate_opacity(&mut self, _: f32) {}
    }

    struct TestCanvasFactory {
        inner: RecordingFactory,
        events: Rc<RefCell<Vec<String>>>,
        ore: Option<OreContextHandle>,
        host: Option<DeferredCanvasHostHandle>,
        on_ore: Option<Box<dyn FnMut()>>,
    }

    impl TestCanvasFactory {
        fn new(events: Rc<RefCell<Vec<String>>>) -> Self {
            Self {
                inner: RecordingFactory::new(),
                events,
                ore: None,
                host: None,
                on_ore: None,
            }
        }
    }

    impl Factory for TestCanvasFactory {
        fn deferred_canvas_host(&mut self) -> Option<DeferredCanvasHostHandle> {
            self.host.clone()
        }
        fn is_render_context(&self) -> bool {
            true
        }
        fn ore(&mut self) -> Option<OreContextHandle> {
            if let Some(callback) = self.on_ore.as_mut() {
                callback();
            }
            self.ore.clone()
        }
        fn make_render_buffer(
            &mut self,
            buffer_type: RenderBufferType,
            flags: RenderBufferFlags,
            size_in_bytes: usize,
        ) -> Box<dyn RenderBuffer> {
            self.inner
                .make_render_buffer(buffer_type, flags, size_in_bytes)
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

        fn make_render_path(&mut self, path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
            self.inner.make_render_path(path, fill_rule)
        }

        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.inner.make_empty_render_path()
        }

        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            self.inner.make_render_paint()
        }

        fn decode_image(
            &mut self,
            data: &[u8],
        ) -> std::result::Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.inner.decode_image(data)
        }

        // This lifecycle fixture supplies a recording canvas, not a GPU
        // allocation. Implement the explicit deferred constructor used by
        // ScriptedCanvas instead of relying on Factory's former eager alias.
        fn make_deferred_render_canvas(
            &mut self,
            width: u32,
            height: u32,
        ) -> std::result::Result<Box<dyn RenderCanvas>, RenderCanvasError> {
            if width == 99 {
                return Err(RenderCanvasError::new("injected allocation failure"));
            }
            self.events
                .borrow_mut()
                .push(format!("allocate:{width}x{height}"));
            Ok(Box::new(TestCanvas {
                width,
                height,
                image: Rc::new(TestCanvasImage {
                    size_state: Default::default(),
                    identity: Rc::new(()),
                    width,
                    height,
                }),
                events: Rc::clone(&self.events),
            }))
        }
    }

    #[test]
    fn allocation_uses_deferred_host_before_late_bound_context_and_preserves_identity() {
        struct Host {
            canvas: Option<RenderCanvasHandle>,
            calls: Rc<RefCell<Vec<(u32, u32)>>>,
        }
        impl nux_render_api::DeferredCanvasHost for Host {
            fn make_content_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Option<RenderCanvasHandle> {
                self.calls.borrow_mut().push((width, height));
                self.canvas.clone()
            }
            fn content_canvas_image(
                &mut self,
                canvas: &RenderCanvasHandle,
            ) -> Option<Rc<dyn RenderImage>> {
                Some(canvas.borrow().render_image())
            }
            fn begin_canvas_content(
                &mut self,
                _: RenderCanvasHandle,
                _: ColorInt,
            ) -> Option<Box<dyn Renderer>> {
                None
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
        }
        let events = Rc::new(RefCell::new(Vec::new()));
        let calls = Rc::new(RefCell::new(Vec::new()));
        let canvas: RenderCanvasHandle = Rc::new(RefCell::new(Box::new(TestCanvas {
            width: 4,
            height: 3,
            image: Rc::new(TestCanvasImage {
                size_state: Default::default(),
                identity: Rc::new(()),
                width: 4,
                height: 3,
            }),
            events: events.clone(),
        })));
        let host = Rc::new(RefCell::new(Host {
            canvas: Some(canvas.clone()),
            calls: calls.clone(),
        }));
        let mut factory = PersistentFactory::new(TestCanvasFactory::new(events.clone()));
        factory.borrow_mut().host = Some(host.clone());
        let vm = ScriptVm::new();
        vm.install_render_factory(&mut factory).unwrap();
        let mut context = factory.persistent_context().unwrap();
        assert!(vm.renderer_bindings.render_context_is_late_bound());
        let allocated =
            allocate_script_render_canvas(&vm.renderer_bindings, &mut context, 4, 3).unwrap();
        assert!(Rc::ptr_eq(&allocated, &canvas));
        assert_eq!(&*calls.borrow(), &[(4, 3)]);
        assert!(events.borrow().is_empty());
        host.borrow_mut().canvas = None;
        assert!(allocate_script_render_canvas(&vm.renderer_bindings, &mut context, 9, 8).is_err());
        assert_eq!(&*calls.borrow(), &[(4, 3), (9, 8)]);
        assert!(
            events.borrow().is_empty(),
            "a host failure must not fall back to context allocation"
        );
    }

    #[test]
    fn a_frame_the_deferred_host_gave_no_renderer_errors_on_every_call_and_still_ends() {
        struct Host {
            canvas: RenderCanvasHandle,
            ends: Rc<RefCell<usize>>,
        }
        impl nux_render_api::DeferredCanvasHost for Host {
            fn make_content_canvas(&mut self, _: u32, _: u32) -> Option<RenderCanvasHandle> {
                Some(self.canvas.clone())
            }
            fn content_canvas_image(
                &mut self,
                canvas: &RenderCanvasHandle,
            ) -> Option<Rc<dyn RenderImage>> {
                Some(canvas.borrow().render_image())
            }
            fn begin_canvas_content(
                &mut self,
                _: RenderCanvasHandle,
                _: ColorInt,
            ) -> Option<Box<dyn Renderer>> {
                None
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {
                *self.ends.borrow_mut() += 1;
            }
        }
        let events = Rc::new(RefCell::new(Vec::new()));
        let ends = Rc::new(RefCell::new(0));
        let canvas: RenderCanvasHandle = Rc::new(RefCell::new(Box::new(TestCanvas {
            width: 4,
            height: 3,
            image: Rc::new(TestCanvasImage {
                size_state: Default::default(),
                identity: Rc::new(()),
                width: 4,
                height: 3,
            }),
            events: events.clone(),
        })));
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(TestCanvasFactory::new(events.clone()));
        factory.borrow_mut().host = Some(Rc::new(RefCell::new(Host {
            canvas,
            ends: ends.clone(),
        })));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        factory.borrow_mut().ore = Some(Rc::new(RefCell::new(
            nux_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
        )));
        let canvas = ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 4, 3).unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();
        vm.lua()
            .load(
                r#"
            local renderer = canvas:beginFrame()
            for _ = 1, 2 do
                local ok, message = pcall(function() renderer:save() end)
                assert(not ok and string.find(tostring(message), 'Renderer is no longer valid', 1, true), tostring(message))
            end
            canvas:endFrame()
            local ok = pcall(function() canvas:endFrame() end)
            assert(not ok)
        "#,
            )
            .exec()
            .unwrap();
        assert_eq!(*ends.borrow(), 1);
    }

    #[test]
    fn path_effect_update_closes_orphan_gpu_pass_and_canvas_on_success_and_error() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(TestCanvasFactory::new(events.clone()));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        factory.borrow_mut().ore = Some(Rc::new(RefCell::new(
            nux_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
        )));
        let canvas = ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 4, 3).unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();
        let (_gpu_instance, gpu_context) = crate::gpu_canvas::ImportedGpuCanvasInstance::new(
            Default::default(),
            vm.renderer_bindings.clone(),
        );
        let gpu = gpu_context.canvas_userdata(vm.lua()).unwrap();
        vm.lua().globals().set("gpu", gpu).unwrap();
        let effect: crate::luau::Table = vm
            .lua()
            .load(
                r#"
            local texture = GPUTexture.new {width = 4, height = 3}
            return { update = function(self, path, node)
                retainedRenderer = canvas:beginFrame {clearColor = false}
                retainedRenderer:save()
                retainedPass = gpu:beginRenderPass {
                    color = {{view = texture:view(), storeOp = 'store'}},
                }
                if failUpdate then error('injected update failure') end
                return path
            end }
        "#,
            )
            .eval()
            .unwrap();
        for fail in [false, true] {
            vm.lua().globals().set("failUpdate", fail).unwrap();
            let result = super::super::lua_path::call_path_effect_update(
                &effect,
                RawPath::new(),
                nux_runtime::ScriptNode::default(),
                None,
            );
            if fail {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("injected update failure")
                );
            } else {
                assert!(result.is_ok());
            }
            vm.lua().load(r#"
                local rendererOk, rendererError = pcall(function() retainedRenderer:save() end)
                assert(not rendererOk and string.find(tostring(rendererError), 'Renderer is no longer valid', 1, true))
                local passOk, passError = pcall(function() retainedPass:finish() end)
                assert(not passOk and string.find(tostring(passError), 'render pass expired', 1, true))
            "#).exec().unwrap();
            assert_eq!(events.borrow().last().map(String::as_str), Some("finish"));
        }
        assert_eq!(
            events
                .borrow()
                .iter()
                .filter(|event| *event == "finish")
                .count(),
            2
        );
        assert_eq!(
            events
                .borrow()
                .iter()
                .filter(|event| *event == "begin:0x00000000")
                .count(),
            2
        );
    }

    #[test]
    fn canvas_ports_deferred_resize_frame_and_renderer_lifecycle() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(TestCanvasFactory::new(Rc::clone(&events)));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let canvas = ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 4, 3).unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();

        let outside = vm
            .lua()
            .load("canvas:beginFrame()")
            .exec()
            .expect_err("recorder gate");
        assert!(
            outside
                .to_string()
                .contains("requires the deferred recorder")
        );

        factory.borrow_mut().ore = Some(Rc::new(RefCell::new(
            nux_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
        )));

        {
            vm.lua()
                .load(
                    "firstImage = canvas.image\n\
                     retained = canvas:beginFrame({ clearColor = 0xff102030 })\n\
                     retained:save()\n\
                     canvas:endFrame()",
                )
                .exec()
                .unwrap();
        }

        let (valid, error): (bool, String) = vm
            .lua()
            .load(
                "local ok, err = pcall(function() retained:save() end)\n\
                 return ok, tostring(err)",
            )
            .eval()
            .unwrap();
        assert!(!valid);
        assert!(error.contains("Renderer is no longer valid"), "{error}");
        assert_eq!(
            events.borrow().as_slice(),
            [
                "allocate:4x3",
                "begin:0xff102030",
                "save",
                "restore",
                "finish"
            ]
        );

        let failed = vm
            .lua()
            .load("canvas:resize(99, 7)")
            .exec()
            .expect_err("injected replacement failure");
        assert!(failed.to_string().contains("failed to create RenderCanvas"));
        // A failed allocation leaves the prior backing alive, but the pending
        // size is retried on field access. Inspect the retained owner itself.
        let canvas: AnyUserData = vm.lua().globals().get("canvas").unwrap();
        let preserved = canvas.borrow::<ScriptedCanvas>().unwrap();
        assert_eq!(preserved.canvas.as_ref().unwrap().borrow().width(), 4);
        let first_image: AnyUserData = vm.lua().globals().get("firstImage").unwrap();
        let preserved_ptr = vm
            .lua()
            .with_vm(|raw| Ok(preserved.image.as_ref().unwrap().to_pointer(raw).unwrap()))
            .unwrap();
        assert_eq!(preserved_ptr, first_image.to_pointer() as u64);
        drop(preserved);

        vm.lua().load("canvas:resize(0, 8)").exec().unwrap();
        let deferred: bool = vm
            .lua()
            .load("return canvas.width == 0 and canvas.height == 0 and canvas.image == nil")
            .eval()
            .unwrap();
        assert!(deferred);

        vm.lua().load("canvas:resize(4, 3)").exec().unwrap();
        {
            vm.lua()
                .load("canvas:beginFrame('non-table descriptors are ignored'); canvas:endFrame()")
                .exec()
                .unwrap();
        }
        assert_eq!(events.borrow().last().map(String::as_str), Some("finish"));

        let creation = ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 99, 7)
            .expect_err("injected initial allocation failure");
        assert!(
            creation
                .to_string()
                .contains("context:canvas() failed to create RenderCanvas")
        );
    }

    // Inventory (lane E1) section 5 row 6: a 2D canvas's size had no cap.
    #[test]
    fn canvas_sizes_are_capped_before_allocation() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(TestCanvasFactory::new(events.clone()));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let error = ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 8193, 1)
            .err()
            .unwrap();
        assert!(
            error
                .to_string()
                .contains("context:canvas(): width and height must be at most 8192 (got 8193x1)"),
            "{error}"
        );
        let canvas = ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 4, 3).unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();
        vm.lua()
            .load(
                r#"
            local ok, message = pcall(function() canvas:resize(1, 8193) end)
            assert(not ok and string.find(tostring(message), 'Canvas:resize(): width and height must be at most 8192', 1, true), tostring(message))
            ok, message = pcall(function() canvas:resize(8192, 2049) end)
            assert(not ok and string.find(tostring(message), 'Canvas:resize(): 8192x2049x1 is more than 16777216 pixels', 1, true), tostring(message))
            assert(canvas.width == 4 and canvas.height == 3, 'a refused resize keeps the backing')
            canvas:resize(8192, 2)
            assert(canvas.width == 8192)
        "#,
            )
            .exec()
            .unwrap();
        assert_eq!(
            &*events.borrow(),
            &["allocate:4x3".to_owned(), "allocate:8192x2".to_owned()],
            "refused sizes never reach the factory"
        );
    }

    fn host_bytes_used(vm: &ScriptVm) -> usize {
        crate::vm::host_memory_budget::HostMemoryBudget::for_lua(vm.lua())
            .unwrap()
            .used()
    }

    // Inventory (lane E1) section 5 row 6: a canvas's backing was charged to
    // nothing; its image keeps the backing past a resize.
    #[test]
    fn canvas_backings_are_charged_while_the_canvas_or_its_image_holds_them() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(TestCanvasFactory::new(events.clone()));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let base = host_bytes_used(&vm);
        let canvas =
            ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 100, 50).unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();
        assert_eq!(host_bytes_used(&vm) - base, 100 * 50 * 4);
        vm.lua()
            .load("image = canvas.image canvas:resize(10, 10)")
            .exec()
            .unwrap();
        vm.lua().gc_collect().unwrap();
        assert_eq!(
            host_bytes_used(&vm) - base,
            100 * 50 * 4 + 10 * 10 * 4,
            "the old image keeps the old backing"
        );
        vm.lua()
            .load("image = nil canvas:resize(0, 0)")
            .exec()
            .unwrap();
        vm.lua().gc_collect().unwrap();
        assert_eq!(host_bytes_used(&vm), base);

        crate::vm::host_memory_budget::HostMemoryBudget::install(vm.lua(), 1000).unwrap();
        factory.borrow_mut().ore = Some(Rc::new(RefCell::new(
            nux_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
        )));
        let (_gpu_instance, gpu_context) = crate::gpu_canvas::ImportedGpuCanvasInstance::new(
            Default::default(),
            vm.renderer_bindings.clone(),
        );
        let gpu = gpu_context.canvas_userdata(vm.lua()).unwrap();
        vm.lua().globals().set("gpu", gpu).unwrap();
        for resize in ["canvas:resize(16, 16)", "gpu:resize(16, 16)"] {
            let (failed, message): (bool, String) = vm
                .lua()
                .load(format!(
                    "local ok, err = pcall(function() {resize} end) return not ok, tostring(err)"
                ))
                .eval()
                .unwrap();
            assert!(
                failed && message.contains("host memory budget"),
                "{resize}: {message}"
            );
        }
        assert_eq!(
            events
                .borrow()
                .iter()
                .filter(|event| event.starts_with("allocate"))
                .count(),
            2,
            "a refused charge never reaches the factory"
        );
    }

    #[test]
    fn begin_frame_leaves_no_unclosed_deferred_pass_on_vm_oom() {
        struct Host {
            canvas: RenderCanvasHandle,
            begins: Rc<RefCell<usize>>,
            ends: Rc<RefCell<usize>>,
        }
        impl nux_render_api::DeferredCanvasHost for Host {
            fn make_content_canvas(&mut self, _: u32, _: u32) -> Option<RenderCanvasHandle> {
                Some(self.canvas.clone())
            }
            fn content_canvas_image(
                &mut self,
                canvas: &RenderCanvasHandle,
            ) -> Option<Rc<dyn RenderImage>> {
                Some(canvas.borrow().render_image())
            }
            fn begin_canvas_content(
                &mut self,
                _: RenderCanvasHandle,
                _: ColorInt,
            ) -> Option<Box<dyn Renderer>> {
                *self.begins.borrow_mut() += 1;
                None
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {
                *self.ends.borrow_mut() += 1;
            }
        }
        let events = Rc::new(RefCell::new(Vec::new()));
        let begins = Rc::new(RefCell::new(0));
        let ends = Rc::new(RefCell::new(0));
        let backing: RenderCanvasHandle = Rc::new(RefCell::new(Box::new(TestCanvas {
            width: 4,
            height: 4,
            image: Rc::new(TestCanvasImage {
                size_state: Default::default(),
                identity: Rc::new(()),
                width: 4,
                height: 4,
            }),
            events: events.clone(),
        })));
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(TestCanvasFactory::new(events.clone()));
        factory.borrow_mut().host = Some(Rc::new(RefCell::new(Host {
            canvas: backing,
            begins: begins.clone(),
            ends: ends.clone(),
        })));
        factory.borrow_mut().ore = Some(Rc::new(RefCell::new(
            nux_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
        )));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let canvas = ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 4, 4).unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();
        let begin_fn: crate::luau::Function = vm
            .lua()
            .load("return function() return canvas:beginFrame() end")
            .eval()
            .unwrap();

        // Tighten the VM memory limit right before invoking `beginFrame()` so
        // allocating the renderer userdata inside `canvas:beginFrame()` fails;
        // `begin_canvas_content` must never be left open without a matching
        // `end_canvas_content`.
        let used = vm.lua().used_memory();
        vm.lua().set_memory_limit(used).unwrap();
        let err = begin_fn.call::<()>(()).unwrap_err();
        assert!(
            err.to_string().contains("memory"),
            "expected VM memory limit error, got: {err}"
        );
        vm.lua().set_memory_limit(16 * 1024 * 1024).unwrap();
        assert_eq!(
            *begins.borrow(),
            *ends.borrow(),
            "every deferred begin_canvas_content must be closed on error"
        );
    }

    #[test]
    fn begin_frame_rejects_reentrant_resize_from_deferred_host() {
        struct ReentrantHost {
            canvas: RenderCanvasHandle,
            lua: Lua,
            resize_error: Rc<RefCell<Option<String>>>,
        }
        impl nux_render_api::DeferredCanvasHost for ReentrantHost {
            fn make_content_canvas(&mut self, _: u32, _: u32) -> Option<RenderCanvasHandle> {
                Some(self.canvas.clone())
            }
            fn content_canvas_image(
                &mut self,
                canvas: &RenderCanvasHandle,
            ) -> Option<Rc<dyn RenderImage>> {
                Some(canvas.borrow().render_image())
            }
            fn begin_canvas_content(
                &mut self,
                _: RenderCanvasHandle,
                _: ColorInt,
            ) -> Option<Box<dyn Renderer>> {
                let err = self
                    .lua
                    .load("canvas:resize(0, 0)")
                    .exec()
                    .err()
                    .map(|e| e.to_string());
                *self.resize_error.borrow_mut() = err;
                None
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
        }
        let events = Rc::new(RefCell::new(Vec::new()));
        let resize_error = Rc::new(RefCell::new(None));
        let backing: RenderCanvasHandle = Rc::new(RefCell::new(Box::new(TestCanvas {
            width: 4,
            height: 4,
            image: Rc::new(TestCanvasImage {
                size_state: Default::default(),
                identity: Rc::new(()),
                width: 4,
                height: 4,
            }),
            events: events.clone(),
        })));
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(TestCanvasFactory::new(events));
        factory.borrow_mut().host = Some(Rc::new(RefCell::new(ReentrantHost {
            canvas: backing,
            lua: vm.lua().clone(),
            resize_error: resize_error.clone(),
        })));
        factory.borrow_mut().ore = Some(Rc::new(RefCell::new(
            nux_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
        )));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let canvas = ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 4, 4).unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();
        vm.lua()
            .load(
                r#"
                local r = canvas:beginFrame()
                assert(r ~= nil)
                assert(canvas.width == 4 and canvas.height == 4)
                canvas:endFrame()
                "#,
            )
            .exec()
            .unwrap();
        let err = resize_error
            .borrow()
            .clone()
            .expect("re-entrant canvas:resize(0, 0) during begin_canvas_content must fail");
        assert!(
            err.contains("active frame"),
            "expected active-frame error, got: {err}"
        );
    }

    #[test]
    fn end_frame_rejects_reentrant_begin_and_resize_during_renderer_restore() {
        struct ReentrantRestoreRenderer {
            lua: Lua,
            begin_error: Rc<RefCell<Option<String>>>,
            resize_error: Rc<RefCell<Option<String>>>,
        }
        impl Renderer for ReentrantRestoreRenderer {
            fn save(&mut self) {}
            fn restore(&mut self) {
                *self.begin_error.borrow_mut() = self
                    .lua
                    .load("canvas:beginFrame()")
                    .exec()
                    .err()
                    .map(|e| e.to_string());
                *self.resize_error.borrow_mut() = self
                    .lua
                    .load("canvas:resize(8, 8)")
                    .exec()
                    .err()
                    .map(|e| e.to_string());
            }
            fn transform(&mut self, _: Mat2D) {}
            fn draw_path(&mut self, _: &dyn RenderPath, _: &dyn RenderPaint) {}
            fn clip_path(&mut self, _: &dyn RenderPath) {}
            fn draw_image(
                &mut self,
                _: Option<&dyn RenderImage>,
                _: ImageSampler,
                _: BlendMode,
                _: f32,
            ) {
            }
            fn modulate_opacity(&mut self, _: f32) {}
            fn draw_image_mesh(
                &mut self,
                _: Option<&dyn RenderImage>,
                _: ImageSampler,
                _: Option<&dyn RenderBuffer>,
                _: Option<&dyn RenderBuffer>,
                _: Option<&dyn RenderBuffer>,
                _: u32,
                _: u32,
                _: BlendMode,
                _: f32,
            ) {
            }
        }
        struct Host {
            canvas: RenderCanvasHandle,
            lua: Lua,
            begin_error: Rc<RefCell<Option<String>>>,
            resize_error: Rc<RefCell<Option<String>>>,
        }
        impl nux_render_api::DeferredCanvasHost for Host {
            fn make_content_canvas(&mut self, _: u32, _: u32) -> Option<RenderCanvasHandle> {
                Some(self.canvas.clone())
            }
            fn content_canvas_image(
                &mut self,
                canvas: &RenderCanvasHandle,
            ) -> Option<Rc<dyn RenderImage>> {
                Some(canvas.borrow().render_image())
            }
            fn begin_canvas_content(
                &mut self,
                _: RenderCanvasHandle,
                _: ColorInt,
            ) -> Option<Box<dyn Renderer>> {
                Some(Box::new(ReentrantRestoreRenderer {
                    lua: self.lua.clone(),
                    begin_error: self.begin_error.clone(),
                    resize_error: self.resize_error.clone(),
                }))
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
        }
        let events = Rc::new(RefCell::new(Vec::new()));
        let begin_error = Rc::new(RefCell::new(None));
        let resize_error = Rc::new(RefCell::new(None));
        let backing: RenderCanvasHandle = Rc::new(RefCell::new(Box::new(TestCanvas {
            width: 4,
            height: 4,
            image: Rc::new(TestCanvasImage {
                size_state: Default::default(),
                identity: Rc::new(()),
                width: 4,
                height: 4,
            }),
            events: events.clone(),
        })));
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(TestCanvasFactory::new(events));
        factory.borrow_mut().host = Some(Rc::new(RefCell::new(Host {
            canvas: backing,
            lua: vm.lua().clone(),
            begin_error: begin_error.clone(),
            resize_error: resize_error.clone(),
        })));
        factory.borrow_mut().ore = Some(Rc::new(RefCell::new(
            nux_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
        )));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let canvas = ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 4, 4).unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();
        vm.lua()
            .load(
                r#"
                local r = canvas:beginFrame()
                r:save()
                canvas:endFrame()
                -- Once endFrame completes, the canvas is usable again.
                canvas:resize(8, 8)
                "#,
            )
            .exec()
            .unwrap();
        let begin_err = begin_error
            .borrow()
            .clone()
            .expect("re-entrant beginFrame during endFrame restore must fail");
        let resize_err = resize_error
            .borrow()
            .clone()
            .expect("re-entrant resize during endFrame restore must fail");
        assert!(begin_err.contains("active frame"), "{begin_err}");
        assert!(resize_err.contains("active frame"), "{resize_err}");
    }

    #[test]
    fn begin_frame_validates_canvas_before_reading_descriptor() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(TestCanvasFactory::new(events));
        factory.borrow_mut().ore = Some(Rc::new(RefCell::new(
            nux_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
        )));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let canvas = ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 4, 4).unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();
        vm.lua()
            .load(
                r#"
                local getter_ran = false
                local desc = setmetatable({}, {
                    __index = function(_, key)
                        getter_ran = true
                        if key == 'clearColor' then
                            canvas:endFrame()
                            return 0
                        end
                        return nil
                    end,
                })
                local r = canvas:beginFrame()
                assert(r ~= nil)
                local ok, err = pcall(function()
                    return canvas:beginFrame(desc)
                end)
                assert(not ok and string.find(tostring(err), 'active frame', 1, true), tostring(err))
                assert(not getter_ran, 'descriptor __index must not run when canvas already has an open frame')
                canvas:endFrame()

                -- On an idle canvas, a descriptor __index must not be able to resize the canvas.
                local resize_ok, resize_err
                local resize_desc = setmetatable({}, {
                    __index = function(_, key)
                        if key == 'clearColor' then
                            resize_ok, resize_err = pcall(function()
                                canvas:resize(0, 0)
                            end)
                            return 0
                        end
                        return nil
                    end,
                })
                local r2 = canvas:beginFrame(resize_desc)
                assert(r2 ~= nil)
                assert(not resize_ok and string.find(tostring(resize_err), 'active frame', 1, true), tostring(resize_err))
                assert(canvas.width == 4 and canvas.height == 4)
                canvas:endFrame()
                "#,
            )
            .exec()
            .unwrap();
    }

    #[test]
    fn satisfy_pending_rejects_reentrant_access_during_backing_allocation() {
        struct ReentrantImageCanvas {
            width: u32,
            height: u32,
            image: Rc<TestCanvasImage>,
            lua: Lua,
            reentrant_error: Rc<RefCell<Option<String>>>,
        }
        impl RenderCanvas for ReentrantImageCanvas {
            fn is_backed(&self) -> bool {
                true
            }
            fn width(&self) -> u32 {
                self.width
            }
            fn height(&self) -> u32 {
                self.height
            }
            fn render_image(&self) -> Rc<dyn RenderImage> {
                if self.reentrant_error.borrow().is_none() {
                    let err = self
                        .lua
                        .load("return canvas.width")
                        .eval::<u32>()
                        .err()
                        .map(|e| e.to_string());
                    *self.reentrant_error.borrow_mut() = err;
                }
                self.image.clone()
            }
            fn begin_frame_with_mode(
                &mut self,
                _: ColorInt,
                _: nux_render_api::RenderCanvasFrameMode,
            ) -> std::result::Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
                Err(RenderCanvasError::new("unused"))
            }
        }
        struct Host {
            lua: Lua,
            allocations: Rc<RefCell<usize>>,
            reentrant_error: Rc<RefCell<Option<String>>>,
        }
        impl nux_render_api::DeferredCanvasHost for Host {
            fn make_content_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Option<RenderCanvasHandle> {
                *self.allocations.borrow_mut() += 1;
                Some(Rc::new(RefCell::new(Box::new(ReentrantImageCanvas {
                    width,
                    height,
                    image: Rc::new(TestCanvasImage {
                        size_state: nux_render_api::RenderImageSizeState::default(),
                        identity: Rc::new(()),
                        width,
                        height,
                    }),
                    lua: self.lua.clone(),
                    reentrant_error: Rc::clone(&self.reentrant_error),
                }))))
            }
            fn content_canvas_image(
                &mut self,
                canvas: &RenderCanvasHandle,
            ) -> Option<Rc<dyn RenderImage>> {
                Some(canvas.borrow().render_image())
            }
            fn begin_canvas_content(
                &mut self,
                _: RenderCanvasHandle,
                _: ColorInt,
            ) -> Option<Box<dyn Renderer>> {
                None
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
        }

        let allocations = Rc::new(RefCell::new(0usize));
        let reentrant_error = Rc::new(RefCell::new(None));
        let events = Rc::new(RefCell::new(Vec::new()));
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(TestCanvasFactory::new(events));
        factory.borrow_mut().host = Some(Rc::new(RefCell::new(Host {
            lua: vm.lua().clone(),
            allocations: Rc::clone(&allocations),
            reentrant_error: Rc::clone(&reentrant_error),
        })));
        factory.borrow_mut().ore = Some(Rc::new(RefCell::new(
            nux_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
        )));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let canvas = ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 0, 0).unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();
        let (width, height): (u32, u32) = vm
            .lua()
            .load(
                r#"
                canvas:resize(8, 6)
                return canvas.width, canvas.height
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!((width, height), (8, 6));
        assert_eq!(
            *allocations.borrow(),
            1,
            "single resize must allocate backing exactly once even if render_image re-enters Lua"
        );
        let err = reentrant_error
            .borrow()
            .clone()
            .expect("re-entrant canvas.width during backing allocation must fail");
        assert!(
            err.contains("in use"),
            "expected Canvas-in-use error, got: {err}"
        );
    }

    #[test]
    fn canvas_resize_rejects_reentrant_resize_during_size_check() {
        struct ReentrantWidthCanvas {
            width: u32,
            height: u32,
            image: Rc<TestCanvasImage>,
            lua: Lua,
            reentrant_error: Rc<RefCell<Option<String>>>,
        }
        impl RenderCanvas for ReentrantWidthCanvas {
            fn is_backed(&self) -> bool {
                true
            }
            fn width(&self) -> u32 {
                if self.reentrant_error.borrow().is_none() {
                    let err = self
                        .lua
                        .load("canvas:resize(0, 0)")
                        .exec()
                        .err()
                        .map(|e| e.to_string());
                    *self.reentrant_error.borrow_mut() = err;
                }
                self.width
            }
            fn height(&self) -> u32 {
                self.height
            }
            fn render_image(&self) -> Rc<dyn RenderImage> {
                self.image.clone()
            }
            fn begin_frame_with_mode(
                &mut self,
                _: ColorInt,
                _: nux_render_api::RenderCanvasFrameMode,
            ) -> std::result::Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
                Err(RenderCanvasError::new("unused"))
            }
        }
        struct Host {
            lua: Lua,
            reentrant_error: Rc<RefCell<Option<String>>>,
        }
        impl nux_render_api::DeferredCanvasHost for Host {
            fn make_content_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Option<RenderCanvasHandle> {
                Some(Rc::new(RefCell::new(Box::new(ReentrantWidthCanvas {
                    width,
                    height,
                    image: Rc::new(TestCanvasImage {
                        size_state: nux_render_api::RenderImageSizeState::default(),
                        identity: Rc::new(()),
                        width,
                        height,
                    }),
                    lua: self.lua.clone(),
                    reentrant_error: Rc::clone(&self.reentrant_error),
                }))))
            }
            fn content_canvas_image(
                &mut self,
                canvas: &RenderCanvasHandle,
            ) -> Option<Rc<dyn RenderImage>> {
                Some(canvas.borrow().render_image())
            }
            fn begin_canvas_content(
                &mut self,
                _: RenderCanvasHandle,
                _: ColorInt,
            ) -> Option<Box<dyn Renderer>> {
                None
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
        }

        let reentrant_error = Rc::new(RefCell::new(None));
        let events = Rc::new(RefCell::new(Vec::new()));
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(TestCanvasFactory::new(events));
        factory.borrow_mut().host = Some(Rc::new(RefCell::new(Host {
            lua: vm.lua().clone(),
            reentrant_error: Rc::clone(&reentrant_error),
        })));
        factory.borrow_mut().ore = Some(Rc::new(RefCell::new(
            nux_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
        )));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let canvas = ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 4, 4).unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();
        let (width, height): (u32, u32) = vm
            .lua()
            .load(
                r#"
                canvas:resize(4, 4)
                return canvas.width, canvas.height
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!((width, height), (4, 4));
        let err = reentrant_error
            .borrow()
            .clone()
            .expect("re-entrant canvas:resize(0, 0) during size check must fail");
        assert!(
            err.contains("in use"),
            "expected Canvas-in-use error, got: {err}"
        );
    }

    #[test]
    fn begin_frame_rejects_reentrant_resize_during_ore_query() {
        let reentrant_error = Rc::new(RefCell::new(None));
        let events = Rc::new(RefCell::new(Vec::new()));
        let vm = ScriptVm::new();
        let lua_for_hook = vm.lua().clone();
        let err_for_hook = Rc::clone(&reentrant_error);
        let mut factory = PersistentFactory::new(TestCanvasFactory::new(events));
        factory.borrow_mut().ore = Some(Rc::new(RefCell::new(
            nux_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
        )));
        factory.borrow_mut().on_ore = Some(Box::new(move || {
            if err_for_hook.borrow().is_none() {
                let err = lua_for_hook
                    .load("canvas:resize(0, 0)")
                    .exec()
                    .err()
                    .map(|e| e.to_string());
                *err_for_hook.borrow_mut() = err;
            }
        }));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let canvas = ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 4, 4).unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();
        vm.lua()
            .load(
                r#"
                local r = canvas:beginFrame()
                assert(r ~= nil)
                assert(canvas.width == 4 and canvas.height == 4)
                canvas:endFrame()
                "#,
            )
            .exec()
            .unwrap();
        let err = reentrant_error
            .borrow()
            .clone()
            .expect("re-entrant canvas:resize(0, 0) during Factory::ore() must fail");
        assert!(
            err.contains("in use"),
            "expected Canvas-in-use error, got: {err}"
        );
    }

    #[test]
    fn getters_defer_pending_resize_while_begin_frame_is_opening() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(TestCanvasFactory::new(events));
        factory.borrow_mut().ore = Some(Rc::new(RefCell::new(
            nux_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
        )));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let canvas = ScriptedCanvas::create(vm.lua(), vm.renderer_bindings.clone(), 4, 4).unwrap();
        let canvas_for_cb = canvas.clone();
        let arm_pending = vm
            .lua()
            .create_function(move |_, (): ()| {
                let mut state = canvas_for_cb.borrow_mut::<ScriptedCanvas>()?;
                state.pending_width = 8;
                state.pending_height = 8;
                Ok(())
            })
            .unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();
        vm.lua().globals().set("arm_pending", arm_pending).unwrap();

        let (w_during, h_during, has_img_during, w_after, h_after): (u32, u32, bool, u32, u32) = vm
            .lua()
            .load(
                r#"
                local w_during, h_during, has_img_during
                local desc = setmetatable({}, {
                    __index = function(_, key)
                        if key == "clearColor" then
                            arm_pending()
                            w_during = canvas.width
                            h_during = canvas.height
                            has_img_during = canvas.image ~= nil
                            return 0
                        end
                        return nil
                    end,
                })
                local r = canvas:beginFrame(desc)
                assert(r ~= nil)
                canvas:endFrame()
                return w_during, h_during, has_img_during, canvas.width, canvas.height
                "#,
            )
            .eval()
            .unwrap();

        assert_eq!(
            w_during, 4,
            "pending resize must not replace backing during beginFrame"
        );
        assert_eq!(
            h_during, 4,
            "pending resize must not replace backing during beginFrame"
        );
        assert!(has_img_during);
        assert_eq!(w_after, 8, "pending resize must apply once frame finishes");
        assert_eq!(h_after, 8, "pending resize must apply once frame finishes");
    }
}
