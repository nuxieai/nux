//! Upstream tests/unit_tests/renderer/ore_deferred_device_state_test.cpp at e3c5dec2.
use super::ore_deferred_context::DeferredOreContext;
use nux_ore_metal::{
    context::{Context, ContextApi, FrameDescriptor, ReplayCaps, ShaderTarget},
    gpu_resource::AnyResourceHandle,
    render_pass::RenderPassApi,
    types::*,
};
use std::{cell::RefCell, ffi::c_void, rc::Rc};
struct FakeDeviceContext {
    base: Context,
}
impl FakeDeviceContext {
    fn new() -> Self {
        Self {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
        }
    }
}
impl ContextApi for FakeDeviceContext {
    fn contextBase(&self) -> &Context {
        &self.base
    }
    fn features(&self) -> Features {
        self.base.features()
    }
    fn lastError(&self) -> String {
        self.base.lastError()
    }
    fn clearLastError(&self) {
        self.base.clearLastError();
    }
    fn setLastError(&self, m: &str) {
        self.base.setLastError(m);
    }
    fn makeBuffer(&mut self, _: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
        None
    }
    fn makeTexture(&mut self, _: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
        None
    }
    fn makeTextureViewImpl(&mut self, _: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
        None
    }
    fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
        None
    }
    fn makeShaderModule(&mut self, _: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
        None
    }
    fn makeBindGroupLayout(&mut self, _: &BindGroupLayoutDesc<'_>) -> Option<AnyResourceHandle> {
        None
    }
    fn makePipeline(
        &mut self,
        _: &PipelineDesc<'_>,
        _: Option<&mut String>,
    ) -> Option<AnyResourceHandle> {
        None
    }
    fn makeBindGroup(&mut self, _: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
        None
    }
    fn beginRenderPass(
        &mut self,
        _: &RenderPassDesc<'_>,
        _: Option<&mut String>,
    ) -> Option<Box<dyn RenderPassApi>> {
        None
    }
    fn beginFrame(&mut self, _: &FrameDescriptor) {}
    fn endFrame(&mut self) {}
    fn waitForGPU(&mut self) {}
    unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
        None
    }
    unsafe fn wrapRiveTexture(
        &mut self,
        _: *mut c_void,
        _: u32,
        _: u32,
    ) -> Option<AnyResourceHandle> {
        None
    }
    fn shaderTarget(&self) -> ShaderTarget {
        ShaderTarget::glsl
    }
}
#[test]
fn recording_context_reports_replay_device_capabilities() {
    let device = Rc::new(RefCell::new(FakeDeviceContext::new()));
    let mut real = device.borrow().features();
    real.colorBufferHalfFloat = true;
    real.maxSamples = 8;
    real.maxTextureSize2D = 16384;
    nux_ore_metal::context_backend_set_features(&device.borrow().base, real);
    {
        let recorder = DeferredOreContext::fromReal(Some(device.clone()));
        assert!(recorder.featuresKnown());
        assert!(recorder.features().colorBufferHalfFloat);
        assert_eq!(recorder.features().maxSamples, 8);
        assert_eq!(recorder.features().maxTextureSize2D, 16384);
    }
    {
        let mut recorder = DeferredOreContext::fromReal(None);
        recorder.bindReal(Some(device.clone()));
        assert!(recorder.featuresKnown());
        assert!(recorder.features().colorBufferHalfFloat);
        assert_eq!(recorder.features().maxSamples, 8);
    }
    {
        let recorder = DeferredOreContext::fromReal(None);
        assert!(!recorder.featuresKnown());
        assert!(!recorder.features().colorBufferHalfFloat);
    }
    {
        let recorder = DeferredOreContext::new(ReplayCaps::from(&*device.borrow()));
        assert!(recorder.featuresKnown());
        assert!(recorder.features().colorBufferHalfFloat);
        assert_eq!(recorder.features().maxSamples, 8);
        assert_eq!(recorder.shaderTarget(), device.borrow().shaderTarget());
    }
    {
        let mut recorder = DeferredOreContext::fromReal(None);
        assert!(!recorder.featuresKnown());
        recorder.bindCaps(ReplayCaps::from(&*device.borrow()));
        assert!(recorder.featuresKnown());
        assert_eq!(recorder.features().maxSamples, 8);
    }
}
#[test]
fn real_context_always_knows_its_capabilities() {
    let device = FakeDeviceContext::new();
    assert!(device.featuresKnown());
}
