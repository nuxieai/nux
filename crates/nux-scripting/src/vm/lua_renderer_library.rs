// Translated from:
// /Users/levi/dev/oss/rive-runtime/src/lua/renderer/lua_renderer_library.cpp
use crate::luau::{Lua, Result};
use nux_render_api::Factory as RenderFactory;
use nux_render_api::{DeferredCanvasHostHandle, OreContextHandle, PersistentFactoryContext};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use super::command_server::PersistentRenderContext;
use super::lua_canvas::ScriptedCanvas;
use super::lua_paint::PaintCache;
use super::lua_path::PathCache;
use super::view_model::ScriptViewModelFrameContext;

#[derive(Clone, Default)]
pub(crate) struct RendererBindings {
    render_context: PersistentRenderContext,
    routing: Rc<RefCell<ScriptingRouting>>,
    open_canvas_frames: Rc<RefCell<OpenCanvasFrames>>,
    fast: Rc<BindingsFastState>,
    paint_cache: Rc<RefCell<PaintCache>>,
    path_cache: Rc<RefCell<PathCache>>,
}

struct BindingsFastState {
    has_persistent_context: Cell<bool>,
    has_routing_context: Cell<bool>,
    open_canvas_frame_count: Cell<usize>,
    next_open_canvas_frame_token: Cell<u64>,
    render_frame_id: Cell<u64>,
    has_factory_frame_id: Cell<bool>,
    factory_epoch: Cell<u64>,
    next_factory_epoch: Cell<u64>,
    reconciler_installed: Cell<bool>,
}

impl Default for BindingsFastState {
    fn default() -> Self {
        Self {
            has_persistent_context: Cell::new(false),
            has_routing_context: Cell::new(false),
            open_canvas_frame_count: Cell::new(0),
            next_open_canvas_frame_token: Cell::new(1),
            render_frame_id: Cell::new(0),
            has_factory_frame_id: Cell::new(false),
            factory_epoch: Cell::new(0),
            next_factory_epoch: Cell::new(1),
            reconciler_installed: Cell::new(false),
        }
    }
}

#[derive(Default)]
struct ScriptingRouting {
    render_context: Option<PersistentFactoryContext>,
}

struct OpenCanvasFrame {
    token: u64,
    canvas: Rc<RefCell<ScriptedCanvas>>,
}

struct OpenCanvasFrames {
    frames: Vec<OpenCanvasFrame>,
    next_token: u64,
}

impl Default for OpenCanvasFrames {
    fn default() -> Self {
        Self {
            frames: Vec::new(),
            next_token: 1,
        }
    }
}

impl RendererBindings {
    pub(super) fn new(_view_model_frame_context: ScriptViewModelFrameContext) -> Self {
        Self {
            render_context: PersistentRenderContext::default(),
            routing: Rc::default(),
            open_canvas_frames: Rc::default(),
            fast: Rc::default(),
            paint_cache: Rc::default(),
            path_cache: Rc::default(),
        }
    }

    pub(crate) fn bootstrap_render_context(&self, factory: &mut dyn RenderFactory) -> Result<()> {
        let changed = self.render_context.install(factory)?;
        self.fast.has_persistent_context.set(true);
        if changed {
            let epoch = self.fast.next_factory_epoch.get();
            self.fast.next_factory_epoch.set(epoch.wrapping_add(1).max(1));
            self.fast.factory_epoch.set(epoch);
            // Defer probing `factory.render_frame_id()` until a draw or Paint.with
            // runs so installation stays borrow-safe when another clone holds a borrow.
            self.fast.has_factory_frame_id.set(false);
            if let Ok(mut cache) = self.paint_cache.try_borrow_mut() {
                cache.reset_for_epoch(epoch);
            }
            if let Ok(mut cache) = self.path_cache.try_borrow_mut() {
                cache.reset_for_epoch(epoch);
            }
        }
        Ok(())
    }

    /// Resolve the active submission frame ID from an already-borrowed factory.
    ///
    /// Returns `None` when a factory that tracks submission boundaries cannot
    /// currently report its frame ID (uncertain observation): callers must
    /// treat `None` as non-reusable so recovery to a newer frame ID can never
    /// rewind or recycle a resource drawn during the uncertain observation.
    #[inline]
    pub(crate) fn resolve_render_frame_id(&self, factory: &dyn RenderFactory) -> Option<u64> {
        if let Some(frame_id) = factory.render_frame_id() {
            self.fast.has_factory_frame_id.set(true);
            Some(frame_id)
        } else if self.fast.has_factory_frame_id.get() {
            None
        } else {
            Some(self.fast.render_frame_id.get())
        }
    }

    #[inline]
    pub(crate) fn render_frame_id(&self) -> Option<u64> {
        if let Some(factory_frame_id) = self
            .render_context
            .try_with_factory(|factory| factory.render_frame_id())
        {
            if let Some(frame_id) = factory_frame_id {
                self.fast.has_factory_frame_id.set(true);
                return Some(frame_id);
            }
            if self.fast.has_factory_frame_id.get() {
                return None;
            }
            return Some(self.fast.render_frame_id.get());
        }
        None
    }

    #[inline]
    pub(crate) fn advance_render_frame(&self) -> u64 {
        let next = self.fast.render_frame_id.get().wrapping_add(1);
        self.fast.render_frame_id.set(next);
        next
    }

    #[inline]
    pub(crate) fn factory_epoch(&self) -> u64 {
        self.fast.factory_epoch.get()
    }

    #[inline]
    pub(super) fn paint_cache(&self) -> &Rc<RefCell<PaintCache>> {
        &self.paint_cache
    }

    #[inline]
    pub(super) fn path_cache(&self) -> &Rc<RefCell<PathCache>> {
        &self.path_cache
    }

    pub(crate) fn register_open_canvas_frame(&self, canvas: Rc<RefCell<ScriptedCanvas>>) {
        if let Ok(mut open) = self.open_canvas_frames.try_borrow_mut() {
            let token = open.next_token;
            open.next_token = token.wrapping_add(1);
            open.frames.push(OpenCanvasFrame { token, canvas });
            self.fast.next_open_canvas_frame_token.set(open.next_token);
            self.fast.open_canvas_frame_count.set(open.frames.len());
        }
    }

    pub(crate) fn unregister_open_canvas_frame(&self, canvas: &Rc<RefCell<ScriptedCanvas>>) {
        if self.fast.open_canvas_frame_count.get() == 0 {
            return;
        }
        if let Ok(mut open) = self.open_canvas_frames.try_borrow_mut()
            && let Some(index) = open
                .frames
                .iter()
                .position(|frame| Rc::ptr_eq(&frame.canvas, canvas))
        {
            open.frames.remove(index);
            self.fast.open_canvas_frame_count.set(open.frames.len());
        }
    }

    #[cfg(test)]
    pub(crate) fn open_canvas_frame_count(&self) -> usize {
        self.fast.open_canvas_frame_count.get()
    }

    pub(crate) fn next_open_canvas_frame_token(&self) -> u64 {
        self.fast.next_open_canvas_frame_token.get()
    }

    pub(crate) fn take_open_canvas_frames_from(
        &self,
        token: u64,
    ) -> Vec<Rc<RefCell<ScriptedCanvas>>> {
        if self.fast.open_canvas_frame_count.get() == 0 {
            return Vec::new();
        }
        let mut taken = Vec::new();
        if let Ok(mut open) = self.open_canvas_frames.try_borrow_mut() {
            open.frames.retain(|frame| {
                if frame.token >= token {
                    taken.push(Rc::clone(&frame.canvas));
                    false
                } else {
                    true
                }
            });
            self.fast.open_canvas_frame_count.set(open.frames.len());
        }
        taken
    }

    pub(crate) fn verify_render_context(&self, factory: &mut dyn RenderFactory) -> Result<()> {
        self.render_context.verify(factory)
    }

    pub(crate) fn install(&self, lua: &Lua) -> Result<()> {
        lua.set_app_data(self.clone());
        super::lua_image::install_image_app_data(lua);
        lua.with_vm(|vm| {
            let mut install = || -> std::result::Result<(), crate::luau::vm::Error> {
                vm.set_app_data(self.clone());
                if !self.fast.reconciler_installed.replace(true) {
                    let budget = super::host_memory_budget::HostMemoryBudget::for_vm(vm);
                    let weak_paths = Rc::downgrade(&self.path_cache);
                    let weak_paints = Rc::downgrade(&self.paint_cache);
                    let budget_for_hook = budget.clone();
                    budget.add_local_reconciler(move |needed_bytes| {
                        let paths_opt = weak_paths.upgrade();
                        let paints_opt = weak_paints.upgrade();
                        if paths_opt.is_none() && paints_opt.is_none() {
                            return false;
                        }
                        if needed_bytes == 0 {
                            return true;
                        }
                        if let Some(paths) = paths_opt {
                            let evicted = paths
                                .try_borrow_mut()
                                .map(|mut cache| {
                                    cache.evict_for_budget(needed_bytes, &budget_for_hook)
                                })
                                .unwrap_or_default();
                            drop(evicted);
                        }
                        if budget_for_hook
                            .limit()
                            .saturating_sub(budget_for_hook.used())
                            < needed_bytes
                            && let Some(paints) = paints_opt
                        {
                            let evicted = paints
                                .try_borrow_mut()
                                .map(|mut cache| cache.evict_retained_gradients())
                                .unwrap_or_default();
                            drop(evicted);
                        }
                        true
                    });
                }
                super::lua_color::install_vm(vm)?;
                super::lua_mat2d::install_vm(vm)?;
                super::lua_path::install_vm(vm)?;
                super::lua_image::install_vm(vm)?;
                super::lua_mesh::install_vm(vm)?;
                self.install_gradient_vm(vm)?;
                self.install_paint_vm(vm)?;
                super::lua_font::register_vm(vm)
            };
            install().map_err(crate::luau::Error::from)
        })
    }

    pub(crate) fn for_vm(vm: &crate::luau::vm::Vm) -> Option<Self> {
        crate::luau::facade_app_data::<Self>(vm)
    }

    pub(crate) fn for_lua(lua: &Lua) -> Option<Self> {
        lua.app_data_ref::<Self>()
            .map(|bindings| bindings.clone())
            .or_else(|| {
                lua.with_vm(|vm| Ok(vm.app_data::<Self>().map(|bindings| (*bindings).clone())))
                    .ok()
                    .flatten()
            })
    }

    pub(crate) fn with_factory<R>(
        &self,
        f: impl FnOnce(&mut dyn RenderFactory) -> Result<R>,
    ) -> Result<R> {
        self.render_context.with_factory(f)
    }

    pub(crate) fn with_factory_borrowed<R>(
        &self,
        f: impl FnOnce(&mut dyn RenderFactory) -> Result<R>,
    ) -> Result<R> {
        self.render_context.with_factory_borrowed(f)
    }

    pub(crate) fn set_render_context(&self, context: Option<PersistentFactoryContext>) {
        if let Ok(mut routing) = self.routing.try_borrow_mut() {
            self.fast.has_routing_context.set(context.is_some());
            routing.render_context = context;
        }
    }
    pub(crate) fn render_context_is_late_bound(&self) -> bool {
        self.routing
            .try_borrow()
            .is_ok_and(|routing| routing.render_context.is_none())
    }
    pub(crate) fn render_context(&self) -> Option<PersistentFactoryContext> {
        if let Some(context) = self
            .routing
            .try_borrow()
            .ok()
            .and_then(|routing| routing.render_context.clone())
        {
            return Some(context);
        }
        self.render_context.try_render_context()
    }
    pub(crate) fn ore_context(&self) -> Option<OreContextHandle> {
        if self.fast.has_persistent_context.get()
            && let Some(context) = self
                .render_context
                .try_with_factory(|factory| factory.ore())
                .flatten()
        {
            return Some(context);
        }
        if !self.fast.has_routing_context.get() {
            return None;
        }
        // Upstream's final fallback uses only the explicitly supplied device.
        self.routing
            .try_borrow()
            .ok()
            .and_then(|routing| routing.render_context.clone())
            .and_then(|context| context.try_with_factory(|factory| factory.ore()).flatten())
    }
    pub(crate) fn deferred_canvas_host(&self) -> Option<DeferredCanvasHostHandle> {
        self.render_context
            .try_with_factory(|factory| factory.deferred_canvas_host())
            .flatten()
    }
    pub(crate) fn canvas_content_host(&self) -> Option<DeferredCanvasHostHandle> {
        self.render_context
            .try_with_factory(|factory| factory.canvas_content_host())
            .flatten()
    }
    pub(crate) fn route_to_import_factory(&self, factory: &mut dyn RenderFactory) {
        let installed = factory.persistent_context().is_some();
        let changed = self.render_context.adopt(factory);
        self.fast.has_persistent_context.set(installed);
        if changed {
            let new_epoch = if installed {
                let epoch = self.fast.next_factory_epoch.get();
                self.fast.next_factory_epoch.set(epoch.wrapping_add(1).max(1));
                self.fast.factory_epoch.set(epoch);
                epoch
            } else {
                self.fast.factory_epoch.set(0);
                0
            };
            self.fast.has_factory_frame_id.set(false);
            if let Ok(mut cache) = self.paint_cache.try_borrow_mut() {
                cache.reset_for_epoch(new_epoch);
            }
            if let Ok(mut cache) = self.path_cache.try_borrow_mut() {
                cache.reset_for_epoch(new_epoch);
            }
        }
        if self.render_context_is_late_bound()
            && let Some(context) = factory.render_context()
        {
            self.set_render_context(Some(context));
        }
    }

    #[inline(never)]
    pub(crate) fn gpu_features(&self, lua: &Lua) -> Result<crate::luau::Table> {
        let table = lua.create_table();
        let (bools, nums) = if let Some(context) = self.ore_context() {
            // Copied out, so the context is not borrowed while the table is
            // written.
            let features = {
                let context = crate::SafeRefCell::safe_borrow(&*context)?;
                context.featuresKnown().then(|| context.features())
            };
            let Some(features) = features else {
                return Err(crate::luau::Error::runtime(
                    "context.features is not available yet: this script is recording for a GPU device that has not been attached, so no capability can be reported without guessing at it. Read features from a method that runs after the first frame instead of at module scope",
                ));
            };
            (
                [
                    features.bc,
                    features.etc2,
                    features.astc,
                    features.anisotropicFiltering,
                    features.texture3D,
                    features.textureArrays,
                    features.colorBufferFloat,
                    features.colorBufferHalfFloat,
                    features.perTargetBlend,
                    features.perTargetWriteMask,
                    features.drawBaseInstance,
                    features.depthBiasClamp,
                ],
                [
                    features.maxTextureSize2D,
                    features.maxTextureSizeCube,
                    features.maxTextureSize3D,
                    features.maxColorAttachments,
                    features.maxUniformBufferSize,
                    features.maxSamplers,
                    features.maxSamples,
                    features.minUniformBufferOffsetAlignment,
                ],
            )
        } else {
            (
                [false; 12],
                [4096u32, 4096, 256, 4, 16384, 16, 4, 256],
            )
        };
        const BOOL_NAMES: [&str; 12] = [
            "bc",
            "etc2",
            "astc",
            "anisotropicFiltering",
            "texture3D",
            "textureArrays",
            "colorBufferFloat",
            "colorBufferHalfFloat",
            "perTargetBlend",
            "perTargetWriteMask",
            "drawBaseInstance",
            "depthBiasClamp",
        ];
        const NUM_NAMES: [&str; 8] = [
            "maxTextureSize2D",
            "maxTextureSizeCube",
            "maxTextureSize3D",
            "maxColorAttachments",
            "maxUniformBufferSize",
            "maxSamplers",
            "maxSamples",
            "minUniformBufferOffsetAlignment",
        ];
        for (name, value) in BOOL_NAMES.into_iter().zip(bools) {
            table.set(name, value)?;
        }
        for (name, value) in NUM_NAMES.into_iter().zip(nums) {
            table.set(name, value)?;
        }
        table.set_readonly(true);
        Ok(table)
    }
}

#[cfg(test)]
mod route_ore_tests {
    use super::*;
    use nux_render_api::{
        ColorInt, FillRule, ImageDecodeError, PersistentFactory, RawPath, RecordingFactory,
        RenderBuffer, RenderBufferFlags, RenderBufferType, RenderImage, RenderPaint, RenderPath,
        RenderShader,
    };
    use nux_renderer::deferred::ore::ore_deferred_context::DeferredOreContext;

    struct DeviceLessOreFactory {
        inner: RecordingFactory,
        ore: OreContextHandle,
    }

    impl RenderFactory for DeviceLessOreFactory {
        fn ore(&mut self) -> Option<OreContextHandle> {
            Some(self.ore.clone())
        }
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
        fn make_render_path(&mut self, path: RawPath, rule: FillRule) -> Box<dyn RenderPath> {
            self.inner.make_render_path(path, rule)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.inner.make_empty_render_path()
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            self.inner.make_render_paint()
        }
        fn decode_image(
            &mut self,
            bytes: &[u8],
        ) -> std::result::Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.inner.decode_image(bytes)
        }
    }

    #[test]
    fn route_to_import_factory_preserves_ore_without_render_device() {
        let bindings = RendererBindings::new(ScriptViewModelFrameContext::default());
        assert!(bindings.ore_context().is_none());

        let ore: OreContextHandle = Rc::new(RefCell::new(DeferredOreContext::fromReal(None)));
        let mut factory = PersistentFactory::new(DeviceLessOreFactory {
            inner: RecordingFactory::new(),
            ore,
        });
        assert!(factory.render_context().is_none());

        bindings.route_to_import_factory(&mut factory);
        assert!(
            bindings.ore_context().is_some(),
            "adopted persistent factory exposing ore() without a render device must remain reachable"
        );

        // Adopting while another proxy temporarily borrows the concrete factory
        // must still record that the persistent factory is installed.
        struct ContextProxyFactory {
            inner: RecordingFactory,
            context: PersistentFactoryContext,
        }
        impl RenderFactory for ContextProxyFactory {
            fn persistent_context(&self) -> Option<PersistentFactoryContext> {
                Some(self.context.clone())
            }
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
            fn make_render_path(&mut self, path: RawPath, rule: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, rule)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> std::result::Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
        }
        let bindings2 = RendererBindings::new(ScriptViewModelFrameContext::default());
        let ctx = factory.persistent_context().expect("persistent context");
        let mut proxy = ContextProxyFactory {
            inner: RecordingFactory::new(),
            context: ctx.clone(),
        };
        let adopted_while_borrowed = ctx.try_with_factory(|_| {
            bindings2.route_to_import_factory(&mut proxy);
        });
        assert!(adopted_while_borrowed.is_some());
        assert!(
            bindings2.ore_context().is_some(),
            "adopted persistent factory must expose ore() once temporary borrow ends"
        );
    }
}
