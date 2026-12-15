// Translated from:
// /Users/levi/dev/oss/rive-runtime/src/lua/renderer/lua_renderer_library.cpp
use crate::luau::{Lua, Result};
use nux_render_api::Factory as RenderFactory;
use nux_render_api::{DeferredCanvasHostHandle, OreContextHandle, PersistentFactoryContext};
use std::{cell::RefCell, rc::Rc};

use super::command_server::PersistentRenderContext;
use super::lua_canvas::ScriptedCanvas;
use super::view_model::ScriptViewModelFrameContext;

#[derive(Clone, Default)]
pub(crate) struct RendererBindings {
    render_context: PersistentRenderContext,
    routing: Rc<RefCell<ScriptingRouting>>,
    open_canvas_frames: Rc<RefCell<OpenCanvasFrames>>,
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
        }
    }

    pub(crate) fn bootstrap_render_context(&self, factory: &mut dyn RenderFactory) -> Result<()> {
        self.render_context.install(factory)
    }

    pub(crate) fn register_open_canvas_frame(&self, canvas: Rc<RefCell<ScriptedCanvas>>) {
        if let Ok(mut open) = self.open_canvas_frames.try_borrow_mut() {
            let token = open.next_token;
            open.next_token = token.wrapping_add(1);
            open.frames.push(OpenCanvasFrame { token, canvas });
        }
    }

    pub(crate) fn unregister_open_canvas_frame(&self, canvas: &Rc<RefCell<ScriptedCanvas>>) {
        if let Ok(mut open) = self.open_canvas_frames.try_borrow_mut()
            && let Some(index) = open
                .frames
                .iter()
                .position(|frame| Rc::ptr_eq(&frame.canvas, canvas))
        {
            open.frames.remove(index);
        }
    }

    #[cfg(test)]
    pub(crate) fn open_canvas_frame_count(&self) -> usize {
        self.open_canvas_frames
            .try_borrow()
            .map_or(0, |open| open.frames.len())
    }

    pub(crate) fn next_open_canvas_frame_token(&self) -> u64 {
        self.open_canvas_frames
            .try_borrow()
            .map_or(0, |open| open.next_token)
    }

    pub(crate) fn take_open_canvas_frames_from(
        &self,
        token: u64,
    ) -> Vec<Rc<RefCell<ScriptedCanvas>>> {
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
        }
        taken
    }

    pub(crate) fn verify_render_context(&self, factory: &mut dyn RenderFactory) -> Result<()> {
        self.render_context.verify(factory)
    }

    pub(crate) fn install(&self, lua: &Lua) -> Result<()> {
        lua.set_app_data(self.clone());
        lua.with_vm(|vm| {
            vm.set_app_data(self.clone());
            Ok(())
        })?;
        super::lua_color::install_color_global(lua)?;
        super::lua_mat2d::install_mat2d_global(lua)?;
        super::lua_path::install_path_global(lua)?;
        super::lua_image::install_image_globals(lua)?;
        super::lua_mesh::install_mesh_globals(lua)?;
        self.install_gradient_global(lua)?;
        self.install_paint_global(lua)?;
        super::lua_font::register(lua)?;
        Ok(())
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
        if let Some(context) = self
            .render_context
            .try_with_factory(|factory| factory.ore())
            .flatten()
        {
            return Some(context);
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
        self.render_context.adopt(factory);
        if self.render_context_is_late_bound()
            && let Some(context) = factory.render_context()
        {
            self.set_render_context(Some(context));
        }
    }

    pub(crate) fn gpu_features(&self, lua: &Lua) -> Result<crate::luau::Table> {
        let table = lua.create_table();
        if let Some(context) = self.ore_context() {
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
            macro_rules! field {
                ($($name:ident),*) => { $(table.set(stringify!($name), features.$name)?;)* };
            }
            field!(
                bc,
                etc2,
                astc,
                maxTextureSize2D,
                maxTextureSizeCube,
                maxTextureSize3D,
                anisotropicFiltering,
                texture3D,
                textureArrays,
                colorBufferFloat,
                colorBufferHalfFloat,
                perTargetBlend,
                perTargetWriteMask,
                drawBaseInstance,
                depthBiasClamp,
                maxColorAttachments,
                maxUniformBufferSize,
                maxSamplers,
                maxSamples,
                minUniformBufferOffsetAlignment
            );
        } else {
            for name in [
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
            ] {
                table.set(name, false)?;
            }
            for (name, value) in [
                ("maxTextureSize2D", 4096u32),
                ("maxTextureSizeCube", 4096),
                ("maxTextureSize3D", 256),
                ("maxColorAttachments", 4),
                ("maxUniformBufferSize", 16384),
                ("maxSamplers", 16),
                ("maxSamples", 4),
                ("minUniformBufferOffsetAlignment", 256),
            ] {
                table.set(name, value)?;
            }
        }
        table.set_readonly(true);
        Ok(table)
    }
}
