//! Literal test-body ports from tests/unit_tests/renderer at e949498e.
mod canvas_schedule_test;
#[cfg(all(
    feature = "rive-decoders",
    any(
        feature = "native-vulkan-experimental",
        feature = "renderer-vulkan",
        feature = "renderer-webgpu",
        feature = "renderer-webgl2",
        feature = "renderer-metal"
    )
))]
mod deferred_canvas_backing_test;
mod deferred_canvas_import_test;
#[cfg(all(
    feature = "rive-decoders",
    any(
        feature = "native-vulkan-experimental",
        feature = "renderer-vulkan",
        feature = "renderer-webgpu",
        feature = "renderer-webgl2",
        feature = "renderer-metal"
    )
))]
mod deferred_canvas_limit_test;
#[cfg(all(
    feature = "rive-decoders",
    any(
        feature = "native-vulkan-experimental",
        feature = "renderer-vulkan",
        feature = "renderer-webgpu",
        feature = "renderer-webgl2",
        feature = "renderer-metal"
    )
))]
mod deferred_canvas_mode_test;
mod deferred_canvas_reframe_test;
mod deferred_mesh_instanced_test;
#[cfg(all(
    feature = "rive-decoders",
    any(target_vendor = "apple", feature = "software-decoders"),
    any(
        feature = "native-vulkan-experimental",
        feature = "renderer-vulkan",
        feature = "renderer-webgpu",
        feature = "renderer-webgl2",
        feature = "renderer-metal"
    )
))]
mod deferred_paint_image_prep_test;
mod deferred_path_geometry_test;
#[cfg(feature = "with-rive-path-query")]
mod deferred_path_query_test;
mod deferred_pending_destroys_test;
mod deferred_replay_order_test;
mod deferred_segment_test;
mod deferred_session_attachment_test;
mod deferred_source_equivalence_test;
mod deferred_transform_shadow_test;
#[cfg(all(
    feature = "rive-decoders",
    any(
        feature = "native-vulkan-experimental",
        feature = "renderer-vulkan",
        feature = "renderer-webgpu",
        feature = "renderer-webgl2",
        feature = "renderer-metal"
    )
))]
mod deferred_worker_handoff_test;
mod foreign_image_registry_test;
mod gpu_census_test;
#[cfg(all(
    feature = "rive-decoders",
    any(target_vendor = "apple", feature = "software-decoders"),
    any(
        feature = "native-vulkan-experimental",
        feature = "renderer-vulkan",
        feature = "renderer-webgpu",
        feature = "renderer-webgl2",
        feature = "renderer-metal"
    )
))]
mod mesh_instanced_batch_test;
#[cfg(all(
    feature = "rive-decoders",
    any(
        feature = "native-vulkan-experimental",
        feature = "renderer-vulkan",
        feature = "renderer-webgpu",
        feature = "renderer-webgl2",
        feature = "renderer-metal"
    )
))]
mod modulate_color_test;
#[cfg(all(
    feature = "rive-decoders",
    any(
        feature = "native-vulkan-experimental",
        feature = "renderer-vulkan",
        feature = "renderer-webgpu",
        feature = "renderer-webgl2",
        feature = "renderer-metal"
    )
))]
mod modulate_opacity_test;
mod ore_deferred_target_test;
#[cfg(all(
    not(target_arch = "wasm32"),
    any(target_vendor = "apple", feature = "software-decoders")
))]
mod parallel_image_decode_test;
#[cfg(all(
    feature = "rive-decoders",
    any(
        feature = "native-vulkan-experimental",
        feature = "renderer-vulkan",
        feature = "renderer-webgpu",
        feature = "renderer-webgl2",
        feature = "renderer-metal"
    )
))]
mod render_context_null;
use super::{deferred_replayer::DeferredFrameSink, render_replay::RendererOwner};
use nux_render_api::*;
use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

pub struct TestSink {
    pub factory: PersistentFactory<SerializingFactory>,
    pub screens: HashMap<u64, RendererOwner>,
    pub opened_canvases: Vec<usize>,
}
impl Default for TestSink {
    fn default() -> Self {
        Self {
            factory: PersistentFactory::new(SerializingFactory::new()),
            screens: HashMap::new(),
            opened_canvases: Vec::new(),
        }
    }
}
impl DeferredFrameSink for TestSink {
    fn render_context(&mut self) -> Option<PersistentFactoryContext> {
        None
    }
    fn factory(&mut self) -> PersistentFactoryContext {
        self.factory.persistent_context().unwrap()
    }
    fn ore_context(&mut self) -> Option<OreContextHandle> {
        None
    }
    fn begin_screen_frame(&mut self, target: u64) -> Option<RendererOwner> {
        self.factory.borrow_mut().frame_size(256, 256);
        self.factory.borrow_mut().add_frame();
        let renderer: RendererOwner = Rc::new(RefCell::new(Box::new(
            self.factory.borrow().make_renderer(),
        )));
        self.screens.insert(target, renderer.clone());
        Some(renderer)
    }
    fn begin_canvas_content(
        &mut self,
        canvas: RenderCanvasHandle,
        _clear: u32,
    ) -> Option<RendererOwner> {
        self.opened_canvases.push(Rc::as_ptr(&canvas) as usize);
        None
    }
}
pub struct ImageInner {
    pub tag: i32,
    pub destroyed: Rc<Cell<bool>>,
}
impl Drop for ImageInner {
    fn drop(&mut self) {
        self.destroyed.set(true);
    }
}
#[derive(Clone)]
pub struct ForeignImage(pub Rc<ImageInner>, nux_render_api::RenderImageSizeState);
impl ForeignImage {
    pub fn new(tag: i32, destroyed: Rc<Cell<bool>>) -> Self {
        Self(Rc::new(ImageInner { tag, destroyed }), Default::default())
    }
}
impl RenderImage for ForeignImage {
    fn image_size_state(&self) -> &nux_render_api::RenderImageSizeState {
        &self.1
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
    fn width(&self) -> u32 {
        self.1.visible_width(4)
    }
    fn height(&self) -> u32 {
        self.1.visible_height(4)
    }
    fn retain_image(&self) -> Rc<dyn RenderImage> {
        Rc::new(self.clone())
    }
    fn image_identity(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }
}
pub struct FakeCanvas {
    // RenderCanvasImage is a stable, texture-free identity even when the
    // upstream fake target marks the canvas backed. No fake GPU image/texture.
    image: Rc<dyn RenderImage>,
}
impl RenderCanvas for FakeCanvas {
    fn is_backed(&self) -> bool {
        true
    }
    fn width(&self) -> u32 {
        8
    }
    fn height(&self) -> u32 {
        8
    }
    fn render_image(&self) -> Rc<dyn RenderImage> {
        self.image.clone()
    }
    fn begin_frame_with_mode(
        &mut self,
        _clear: u32,
        _mode: nux_render_api::RenderCanvasFrameMode,
    ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
        Err(RenderCanvasError::unsupported())
    }
}
pub fn fake_canvas() -> RenderCanvasHandle {
    Rc::new(RefCell::new(Box::new(FakeCanvas {
        image: Rc::new(FakeCanvasImage(Rc::new(()), Default::default())),
    })))
}

#[derive(Clone)]
struct FakeCanvasImage(Rc<()>, nux_render_api::RenderImageSizeState);
impl RenderImage for FakeCanvasImage {
    fn image_size_state(&self) -> &nux_render_api::RenderImageSizeState {
        &self.1
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
    fn width(&self) -> u32 {
        self.1.visible_width(8)
    }
    fn height(&self) -> u32 {
        self.1.visible_height(8)
    }
    fn retain_image(&self) -> Rc<dyn RenderImage> {
        Rc::new(self.clone())
    }
    fn image_identity(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }
}
