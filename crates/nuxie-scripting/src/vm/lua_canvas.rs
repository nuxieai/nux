//! Direct owner for the 2D `ScriptedCanvas` portion of pinned
//! `src/lua/renderer/lua_gpu.cpp`.

use std::cell::RefCell;
use std::rc::Rc;

use crate::luau::{AnyUserData, Lua, Result, UserData, UserDataFields, UserDataMethods, Value};
use nuxie_render_api::{
    BlendMode, DeferredCanvasHostHandle, Factory, ImageSampler, Mat2D, PersistentFactoryContext,
    RenderBuffer, RenderCanvasError, RenderCanvasFrame, RenderCanvasHandle, RenderImage,
    RenderPaint, RenderPath, Renderer,
};

use super::lua_image::ScriptedImage;
use super::lua_renderer::ScriptedRenderer;
use super::lua_renderer_library::RendererBindings;
use crate::gpu_canvas::ore::{GpuCharge, canvas_bytes, charge_gpu_bytes, check_gpu_size};

pub(super) struct ScriptedCanvas {
    bindings: RendererBindings,
    canvas: Option<RenderCanvasHandle>,
    render_context: Option<PersistentFactoryContext>,
    pending_width: u32,
    pending_height: u32,
    image: Option<AnyUserData>,
    /// [`canvas_bytes`] of the backing, shared with its image.
    charge: Option<GpuCharge>,
    frame: Option<OpenFrame>,
    renderer: Option<AnyUserData>,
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
fn new_backing(
    lua: &Lua,
    bindings: &RendererBindings,
    context: &mut PersistentFactoryContext,
    width: u32,
    height: u32,
    caller: &str,
) -> Result<(RenderCanvasHandle, AnyUserData, GpuCharge)> {
    let charge = charge_gpu_bytes(lua, canvas_bytes(width, height))?;
    let canvas = allocate_script_render_canvas(bindings, context, width, height).map_err(|_| {
        crate::luau::Error::runtime(format!("{caller} failed to create RenderCanvas"))
    })?;
    let image = lua.create_userdata(ScriptedImage::from_render_canvas(
        Rc::clone(&canvas),
        Some(Rc::clone(&charge)),
    )?)?;
    Ok((canvas, image, charge))
}

impl ScriptedCanvas {
    pub(super) fn create(
        lua: &Lua,
        bindings: RendererBindings,
        width: u32,
        height: u32,
    ) -> Result<AnyUserData> {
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
            renderer: None,
        };
        if width != 0 && height != 0 {
            check_gpu_size("context:canvas()", width, height, 1)?;
            if let Some(context) = canvas.render_context.as_mut() {
                let backing = new_backing(
                    lua,
                    &canvas.bindings,
                    context,
                    width,
                    height,
                    "context:canvas()",
                )?;
                canvas.set_backing(backing);
            } else {
                if canvas.bindings.deferred_canvas_host().is_none() {
                    return Err(crate::luau::Error::runtime(
                        "context:canvas() requires a RenderContext — call setRenderContext() first",
                    ));
                }
                canvas.pending_width = width;
                canvas.pending_height = height;
            }
        }
        lua.create_userdata(canvas)
    }

    fn set_backing(
        &mut self,
        (canvas, image, charge): (RenderCanvasHandle, AnyUserData, GpuCharge),
    ) {
        self.image = Some(image);
        self.charge = Some(charge);
        self.canvas = Some(canvas);
        self.pending_width = 0;
        self.pending_height = 0;
    }

    fn satisfy_pending(&mut self, lua: &Lua) -> Result<()> {
        if self.pending_width == 0 || self.pending_height == 0 {
            return Ok(());
        }
        let Some(context) = self.bindings.render_context() else {
            return Ok(());
        };
        let context = self.render_context.insert(context);
        let backing = new_backing(
            lua,
            &self.bindings,
            context,
            self.pending_width,
            self.pending_height,
            "Canvas:resize()",
        )?;
        self.set_backing(backing);
        Ok(())
    }

    /// Ends `frame`, the one this canvas held open (taken out of
    /// `self.frame` by the caller).
    fn end_frame(&mut self, userdata: &AnyUserData, frame: OpenFrame) -> Result<()> {
        self.bindings.unregister_open_canvas_frame(userdata);
        self.end_renderer();
        frame.finish()
    }

    fn end_renderer(&mut self) {
        if let Some(renderer) = self.renderer.take()
            && let Ok(renderer) = renderer.borrow::<ScriptedRenderer>()
        {
            renderer.end(None);
        }
    }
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
    for userdata in frames {
        let mut canvas = userdata.borrow_mut::<ScriptedCanvas>()?;
        if let Some(frame) = canvas.frame.take() {
            canvas.end_frame(&userdata, frame)?;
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
        mode: nuxie_render_api::LayerMaskMode,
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
        instances: Option<&nuxie_render_api::ImageMeshInstancesHandle>,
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
    fn clip_stroke(&mut self, path: &dyn RenderPath, params: &nuxie_render_api::StrokeParams) {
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

impl UserData for ScriptedCanvas {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_function_get("image", |lua, userdata| {
            let mut this = userdata.borrow_mut::<Self>()?;
            this.satisfy_pending(lua)?;
            Ok(this
                .image
                .clone()
                .map(Value::UserData)
                .unwrap_or(Value::Nil))
        });
        fields.add_field_function_get("width", |lua, userdata| {
            let mut this = userdata.borrow_mut::<Self>()?;
            this.satisfy_pending(lua)?;
            match this.canvas.as_ref() {
                Some(canvas) => Ok(crate::SafeRefCell::safe_borrow(&**canvas)?.width()),
                None => Ok(this.pending_width),
            }
        });
        fields.add_field_function_get("height", |lua, userdata| {
            let mut this = userdata.borrow_mut::<Self>()?;
            this.satisfy_pending(lua)?;
            match this.canvas.as_ref() {
                Some(canvas) => Ok(crate::SafeRefCell::safe_borrow(&**canvas)?.height()),
                None => Ok(this.pending_height),
            }
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("resize", |lua, this, (width, height): (u32, u32)| {
            if this.frame.is_some() {
                return Err(crate::luau::Error::runtime(
                    "Canvas:resize() called during an active frame",
                ));
            }
            if width == 0 || height == 0 {
                this.image = None;
                this.canvas = None;
                this.charge = None;
                this.pending_width = 0;
                this.pending_height = 0;
                return Ok(());
            }
            if let Some(canvas) = this.canvas.as_ref() {
                let canvas = crate::SafeRefCell::safe_borrow(&**canvas)?;
                if canvas.width() == width && canvas.height() == height {
                    return Ok(());
                }
            }
            check_gpu_size("Canvas:resize()", width, height, 1)?;
            this.pending_width = width;
            this.pending_height = height;
            this.satisfy_pending(lua)
        });
        methods.add_function_lent(
            "beginFrame",
            |lua, loan, (userdata, descriptor): (AnyUserData, Option<Value>)| {
                let mut this = userdata.borrow_mut::<Self>()?;
                this.satisfy_pending(lua)?;
                if this.render_context.is_none() {
                    return Err(crate::luau::Error::runtime("Canvas: renderCtx not initialized"));
                }
                let recording = match this.bindings.ore_context() {
                    Some(context) => crate::SafeRefCell::safe_borrow(&*context)?.isRecording(),
                    None => false,
                };
                if !recording {
                    return Err(crate::luau::Error::runtime(
                        "Canvas:beginFrame() requires the deferred recorder",
                    ));
                }
                if this.frame.is_some() {
                    return Err(crate::luau::Error::runtime(
                        "Canvas:beginFrame() called during an active frame",
                    ));
                }
                let canvas = this.canvas.clone().ok_or_else(|| {
                    crate::luau::Error::runtime(
                        "Canvas:beginFrame() called on a zero-sized canvas; call canvas:resize(w, h) first",
                    )
                })?;
                let clear_color = match descriptor {
                    Some(Value::Table(descriptor)) => {
                        lua.coerce_number(descriptor.get_with::<Value>(loan, "clearColor")?)?
                            .unwrap_or(0.0) as u32
                    }
                    _ => 0,
                };
                let frame = if let Some(host) = this.bindings.deferred_canvas_host() {
                    let renderer = crate::SafeRefCell::safe_borrow_mut(&*host)?
                        .begin_canvas_content(Rc::clone(&canvas), clear_color);
                    match renderer {
                        Some(renderer) => OpenFrame::drawing(Box::new(DeferredCanvasFrame { host, canvas, renderer })),
                        None => OpenFrame::WithoutRenderer { host, canvas },
                    }
                } else {
                    OpenFrame::drawing(
                        crate::SafeRefCell::safe_borrow_mut(&*canvas)?
                            .begin_frame(clear_color)
                            .map_err(|error| crate::luau::Error::runtime(error.to_string()))?,
                    )
                };
                let drawing = frame.drawing_target();
                this.frame = Some(frame);
                this.bindings.register_open_canvas_frame(userdata.clone());
                let renderer = ScriptedRenderer::create_canvas_userdata(
                    lua,
                    drawing,
                    this.bindings.clone(),
                )?;
                this.renderer = Some(renderer.clone());
                Ok(renderer)
            },
        );
        methods.add_function("endFrame", |_, userdata: AnyUserData| {
            let mut this = userdata.borrow_mut::<Self>()?;
            let Some(frame) = this.frame.take() else {
                return Err(crate::luau::Error::runtime(
                    "Canvas:endFrame() called without beginFrame()",
                ));
            };
            this.end_frame(&userdata, frame)
        });
    }
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::*;
    use std::any::Any;
    use std::cell::RefCell;
    use std::rc::Rc;

    use nuxie_render_api::{
        BlendMode, ColorInt, Factory, FillRule, ImageDecodeError, ImageSampler, Mat2D,
        OreContextHandle, PersistentFactory, RawPath, RecordingFactory, RenderBuffer,
        RenderBufferFlags, RenderBufferType, RenderCanvas, RenderCanvasError, RenderImage,
        RenderPaint, RenderPath, RenderShader, Renderer,
    };

    use crate::vm::ScriptVm;

    #[derive(Clone)]
    struct TestCanvasImage {
        size_state: nuxie_render_api::RenderImageSizeState,
        identity: Rc<()>,
        width: u32,
        height: u32,
    }

    impl RenderImage for TestCanvasImage {
        fn image_size_state(&self) -> &nuxie_render_api::RenderImageSizeState {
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
            _mode: nuxie_render_api::RenderCanvasFrameMode,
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
    }

    impl TestCanvasFactory {
        fn new(events: Rc<RefCell<Vec<String>>>) -> Self {
            Self {
                inner: RecordingFactory::new(),
                events,
                ore: None,
                host: None,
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
        impl nuxie_render_api::DeferredCanvasHost for Host {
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
        impl nuxie_render_api::DeferredCanvasHost for Host {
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
            nuxie_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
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
            nuxie_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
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
                nuxie_runtime::ScriptNode::default(),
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
            nuxie_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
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
        assert_eq!(preserved.image.as_ref(), Some(&first_image));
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
            nuxie_renderer::deferred::ore::ore_deferred_context::DeferredOreContext::fromReal(None),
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
}
