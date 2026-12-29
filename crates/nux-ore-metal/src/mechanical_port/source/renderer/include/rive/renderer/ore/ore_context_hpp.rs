/*
 * Copyright 2025 Rive
 */

// #pragma once

// #include <cstdarg>
// #include <cstdio>
// #include <cstdlib>
// #include <memory>
// #include <string>
// #include <vector>
// #include "rive/refcnt.hpp"
// #include "rive/renderer/render_canvas.hpp"
// #include "rive/renderer/rive_render_image.hpp"
// #include "rive/renderer/ore/ore_types.hpp"
// #include "rive/renderer/ore/ore_buffer.hpp"
// #include "rive/renderer/ore/ore_texture.hpp"
// #include "rive/renderer/ore/ore_sampler.hpp"
// #include "rive/renderer/ore/ore_shader_module.hpp"
// #include "rive/renderer/ore/ore_pipeline.hpp"
// #include "rive/renderer/ore/ore_bind_group.hpp"
// #include "rive/renderer/ore/ore_render_pass.hpp"
// #include "rive/renderer/ore/cmd/ore_command_buffer.hpp"
//
// namespace rive
// {
// class RenderImage;
// }

// Mechanical translation of the complete pinned source header
// renderer/include/rive/renderer/ore/ore_context.hpp.
// Upstream source revision: 675703b9fd71e982eaf97c034b313eba9bde63f4

#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(non_upper_case_globals)]
use super::*;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::{Rc, Weak as RcWeak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone, Debug)]
pub struct GpuPassTiming {
    pub label: String,
    pub milliseconds: f64,
}

/// Optional vertex-buffer layout hint attached to [`ShaderPrewarmPipelineHint`].
#[derive(Clone, Debug)]
pub struct ShaderPrewarmVertexBufferHint {
    pub stride: u32,
    pub step_mode: VertexStepMode,
    /// `(shader_slot, byte_offset, format)` triples matching `VertexAttribute`.
    pub attributes: Vec<(u32, u32, VertexFormat)>,
}

/// Optional canonical render-pipeline hint attached to [`ContextApi::prewarmShaderSource`].
/// Backends with thread-safe pipeline compilation (e.g. Apple Metal) may compile
/// the matching `MTLRenderPipelineState` off-thread immediately after compiling
/// the shader library so first draw hits both library and PSO caches.
#[derive(Clone)]
pub struct ShaderPrewarmPipelineHint {
    pub vertex_entry: String,
    pub fragment_entry: Option<String>,
    pub vertex_buffers: Vec<ShaderPrewarmVertexBufferHint>,
    pub color_targets: Vec<ColorTargetState>,
    pub depth_format: TextureFormat,
    pub sample_count: u32,
    pub label: Option<String>,
    /// `true` for speculative / secondary variants (e.g. dynamic `AlphaBlend`,
    /// unbound `vs_main_instanced`, deferred routes) that must never evict
    /// higher-priority active mounted shader libraries or PSOs when the
    /// bounded prewarm cache is at capacity.
    pub speculative: bool,
}

pub const kGpuProfileReportFrames: u32 = 120;

fn profile_env_enabled() -> bool {
    context_env_enabled("RIVE_ORE_GPU_PROFILE")
}

fn context_env_enabled(name: &str) -> bool {
    #[cfg(feature = "no-getenv")]
    {
        let _ = name;
        false
    }
    #[cfg(not(feature = "no-getenv"))]
    {
        std::env::var_os(name).is_some()
    }
}

#[derive(Default)]
pub(crate) struct GpuProfileState {
    pub(crate) totalIndex: HashMap<String, u32>,
    pub(crate) totals: Vec<(String, f64)>,
    pub(crate) frames: u32,
}

pub use crate::mechanical_port::source::renderer::src::ore::ore_context_cpp::gpuPassLabel;

use super::super::gpu_resource_hpp::{
    AnyResourceHandle, GPUResourceManager, ResourceDomain, ResourceFinalReleaseDrain,
};
use super::ore_types_hpp::{
    BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc, RenderPassDesc,
    SamplerDesc, ShaderModuleDesc, TextureDesc, TextureFormat, TextureType, TextureViewDesc,
};
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use crate::mechanical_port::source::renderer::src::ore::metal::ore_buffer_metal_hpp::BufferErrorSink;
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use crate::mechanical_port::source::renderer::src::ore::metal::ore_texture_metal_hpp::TextureViewMetal;

// namespace rive::gpu
// class RenderCanvas;
// class Texture;
// The source GPU host objects remain opaque to this source-shaped header.

// namespace rive::ore

// RSTB asset target ID. Wire format, must match editor export. 4 is unused.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderTarget {
    // enum class ShaderTarget : uint8_t
    wgsl = 0,
    glsl = 1,
    msl = 2,
    hlsl = 3,
    spirv = 5,
}

pub trait ActiveRenderPass {
    fn isFinished(&self) -> bool;
    fn finish(&self);
    fn detachContext(&self) {}
}

struct OpenRenderPass {
    token: u64,
    pass: RcWeak<dyn ActiveRenderPass>,
    stream: crate::ore_cmd::ore_command_buffer::SharedOreCommandBuffer,
    beginOffset: usize,
}

pub struct OpenRenderPassRegistry {
    passes: RefCell<Vec<OpenRenderPass>>,
    nextToken: Cell<u64>,
}
impl Default for OpenRenderPassRegistry {
    fn default() -> Self {
        Self {
            passes: RefCell::new(Vec::new()),
            nextToken: Cell::new(1),
        }
    }
}
impl Drop for OpenRenderPassRegistry {
    fn drop(&mut self) {
        self.detach();
    }
}
impl OpenRenderPassRegistry {
    fn detach(&self) {
        for open in self.passes.borrow().iter() {
            if let Some(pass) = open.pass.upgrade() {
                pass.detachContext();
            }
        }
        self.passes.borrow_mut().clear();
    }
    pub(crate) fn begin(
        &self,
        pass: RcWeak<dyn ActiveRenderPass>,
        stream: crate::ore_cmd::ore_command_buffer::SharedOreCommandBuffer,
    ) -> u64 {
        let token = self.nextToken.get();
        self.nextToken.set(token.wrapping_add(1));
        let beginOffset = stream.borrow().command_bytes().len();
        self.passes.borrow_mut().push(OpenRenderPass {
            token,
            pass,
            stream,
            beginOffset,
        });
        token
    }
    pub(crate) fn replacePass(&self, token: u64, pass: RcWeak<dyn ActiveRenderPass>) {
        if let Some(open) = self
            .passes
            .borrow_mut()
            .iter_mut()
            .find(|open| open.token == token)
        {
            open.pass = pass;
        }
    }
    fn finishInnermost(&self) {
        let entry = self
            .passes
            .borrow()
            .last()
            .map(|open| (open.token, open.pass.clone()));
        if let Some((token, pass)) = entry {
            if let Some(pass) = pass.upgrade() {
                pass.finish();
            }
            let mut passes = self.passes.borrow_mut();
            if passes.last().is_some_and(|open| open.token == token) {
                passes.pop();
            }
        }
    }
    pub(crate) fn finishNested(&self, token: u64) {
        while self
            .passes
            .borrow()
            .last()
            .is_some_and(|open| open.token != token)
        {
            self.finishInnermost();
        }
    }
    pub(crate) fn finishOpen(&self, token: u64) {
        let mut passes = self.passes.borrow_mut();
        if let Some(i) = passes.iter().rposition(|open| open.token == token) {
            let entry = passes.remove(i);
            if i > 0 && Rc::ptr_eq(&passes[i - 1].stream, &entry.stream) {
                let outer = &mut passes[i - 1];
                outer.beginOffset = entry
                    .stream
                    .borrow_mut()
                    .hoistNestedRenderPass(outer.beginOffset, entry.beginOffset);
            }
        }
    }
    pub fn finishOpenRenderPassesFrom(&self, token: u64) -> usize {
        let mut count = 0;
        while self
            .passes
            .borrow()
            .last()
            .is_some_and(|open| open.token >= token)
        {
            self.finishInnermost();
            count += 1;
        }
        count
    }
}

/// Cross-cutting Context state. Resources receive only a weak error sink
/// plus cloned manager; recorded passes use the separate weak registry.
pub struct ContextState {
    gpuProfiling: AtomicBool,
    pub(crate) gpuProfile: Mutex<GpuProfileState>,
    // Rust safety sidecars. Identity remains tied to this source Context;
    // a concrete backend may clone only the drain into its execution root so
    // destruction can finish after the ORE Context has gone away.
    domainIdentity: Arc<()>,
    domainFinalReleases: ResourceFinalReleaseDrain,
    // Rust declaration order matches the required source destruction order.
    manager: Option<GPUResourceManager>,
    lastError: Mutex<String>,
    features: Mutex<Features>,
}

impl ContextState {
    pub fn new(features: Features, manager: Option<GPUResourceManager>) -> Arc<Self> {
        Self::newWithFinalReleaseDrain(features, manager, ResourceFinalReleaseDrain::new())
    }

    #[doc(hidden)]
    pub fn newWithFinalReleaseDrain(
        features: Features,
        manager: Option<GPUResourceManager>,
        domainFinalReleases: ResourceFinalReleaseDrain,
    ) -> Arc<Self> {
        Arc::new(Self {
            gpuProfiling: AtomicBool::new(profile_env_enabled()),
            gpuProfile: Mutex::new(GpuProfileState::default()),
            domainIdentity: Arc::new(()),
            domainFinalReleases,
            manager,
            lastError: Mutex::new(String::new()),
            features: Mutex::new(features),
        })
    }

    fn lockLastError(&self) -> MutexGuard<'_, String> {
        self.lastError
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn features(&self) -> Features {
        *self
            .features
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn gpuProfiling(&self) -> bool {
        self.gpuProfiling.load(Ordering::Relaxed)
    }

    pub fn setGpuProfiling(&self, on: bool) {
        self.gpuProfiling.store(on, Ordering::Relaxed);
    }

    pub fn clearGpuPassTimings(&self) {
        *self
            .gpuProfile
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = GpuProfileState::default();
    }

    pub fn manager(&self) -> Option<GPUResourceManager> {
        self.manager.clone()
    }

    pub fn resourceDomain(&self) -> ResourceDomain {
        self.domainFinalReleases
            .resource_domain(&self.domainIdentity)
    }

    pub fn resourceFinalReleaseDrain(&self) -> ResourceFinalReleaseDrain {
        self.domainFinalReleases.clone()
    }

    pub fn lastError(&self) -> String {
        self.lockLastError().clone()
    }

    pub fn clearLastError(&self) {
        self.lockLastError().clear();
    }

    pub fn setLastError(&self, message: impl Into<String>) {
        *self.lockLastError() = message.into();
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl BufferErrorSink for ContextState {
    fn setBufferError(&self, message: &str) {
        self.setLastError(message);
    }
}

pub trait ContextApi {
    fn contextBase(&self) -> &Context;
    fn gpuProfiling(&self) -> bool {
        self.contextBase().gpuProfiling()
    }
    fn setGpuProfiling(&self, on: bool) {
        self.contextBase().setGpuProfiling(on);
    }
    fn publishGpuPassTimings(&self, rows: &[GpuPassTiming]) {
        self.contextBase().state.publishGpuPassTimings(rows);
    }
    unsafe fn wrapRenderTarget(&mut self, _target: RenderTargetInfo) -> Option<AnyResourceHandle> {
        None
    }
    fn targetView(&mut self) -> Option<AnyResourceHandle> {
        None
    }
    // False where the host can never expose its target, so scripts get nil
    // and keep a gpuCanvas instead.
    fn exposesTarget(&self) -> bool {
        false
    }
    /// Returns `true` if a render pass has already drawn into `targetView()`
    /// during the current frame (e.g. a script `GPUTarget:beginRenderPass()`),
    /// so subsequent direct-to-screen passes must preserve prior contents with
    /// `LoadOp::load` instead of clearing the target.
    fn targetDrawn(&self) -> bool {
        false
    }
    fn setRenderTarget(&self, target: Option<RenderTargetInfo>) {
        *self.contextBase().renderTarget.borrow_mut() = target;
    }
    fn renderTarget(&self) -> Option<RenderTargetInfo> {
        self.contextBase().renderTarget.borrow().clone()
    }
    /// Forwarding facades project the native replay context without retaining
    /// either that context or its host. Ordinary contexts use their own handle.
    fn inlineReplayContext(&self) -> Option<RcWeak<RefCell<dyn ContextApi>>> {
        None
    }
    fn findInternedBindGroupLayout(&self, layoutId: u64) -> Option<AnyResourceHandle> {
        self.contextBase().findInternedBindGroupLayout(layoutId)
    }
    fn internBindGroupLayout(&self, layoutId: u64, layout: AnyResourceHandle) {
        self.contextBase().internBindGroupLayout(layoutId, layout);
    }
    fn clearInternedBindGroupLayouts(&self) {
        self.contextBase().clearInternedBindGroupLayouts();
    }
    fn canvasTargetFormat(&self) -> TextureFormat {
        TextureFormat::rgba8unorm
    }
    fn isRecording(&self) -> bool {
        false
    }
    /// True when an immediate (non-recording) ORE context supports direct
    /// scripted render passes (`GPUCanvas:beginRenderPass`, `Canvas:beginFrame`,
    /// and `context.target` when `exposesTarget()` is also true).
    fn supportsDirectScriptPasses(&self) -> bool {
        false
    }
    /// Eagerly validate a render-pass descriptor before `beginRecordedRenderPass`
    /// wraps it in an inline recorded pass. Returning `Err(message)` records
    /// `lastError` and causes `beginRecordedRenderPass` to return `None`.
    fn validateRecordedRenderPass(&self, _desc: &RenderPassDesc<'_>) -> Result<(), String> {
        Ok(())
    }
    fn featuresKnown(&self) -> bool {
        true
    }
    fn deferredRecording(&self) -> bool {
        self.contextBase().deferredRecording()
    }
    fn setDeferredRecording(&self, deferred: bool) {
        self.contextBase().setDeferredRecording(deferred);
    }
    fn usesDeferredFrameReplay(&self) -> bool {
        false
    }
    fn pendingFrame(&self) -> crate::ore_cmd::ore_command_buffer::SharedOreCommandBuffer {
        self.contextBase().pendingFrame()
    }
    /// Keeps `owner` alive for as long as this context's frame recording
    /// holds what it captured so far (resource handles, blob copies of
    /// buffer data and texture uploads), that is until the recording is
    /// reset. Contexts that hold nothing past the call drop `owner` here.
    fn keepWithRecording(&self, _owner: Rc<dyn std::any::Any>) {}
    fn recordWrapCanvasImage(&mut self, _canvas: CanvasTextureInfo) -> Option<AnyResourceHandle> {
        None
    }
    fn recordWrapForeignImageView(&mut self, _image: CanvasImageInfo) -> Option<AnyResourceHandle> {
        None
    }
    fn recordWrapImageView(
        &mut self,
        _image_id: u32,
        _width: u32,
        _height: u32,
    ) -> Option<AnyResourceHandle> {
        None
    }
    /// The source canvas' image/texture fields supplied across the opaque
    /// host seam for the canvas sampling wrap.
    unsafe fn wrapCanvasSampleView(
        &mut self,
        canvas: CanvasTextureInfo,
    ) -> Option<AnyResourceHandle> {
        unsafe { self.wrapRiveTexture(canvas.texture, canvas.width, canvas.height) }
    }
    unsafe fn wrapCanvasTextureInfo(
        &mut self,
        canvas: CanvasTextureInfo,
    ) -> Option<AnyResourceHandle> {
        unsafe { self.wrapCanvasTexture(canvas.canvas) }
    }
    /// Immediate Image:view sampling boundary, wrapping the projected image texture.
    unsafe fn wrapImageSampleView(
        &mut self,
        image: CanvasTextureInfo,
    ) -> Option<AnyResourceHandle> {
        unsafe { self.wrapRiveTexture(image.texture, image.width, image.height) }
    }
    fn features(&self) -> Features;
    fn lastError(&self) -> String;
    fn nextRenderPassToken(&self) -> u64 {
        self.contextBase().nextRenderPassToken()
    }
    fn hasOpenRenderPasses(&self) -> bool {
        self.contextBase().hasOpenRenderPasses()
    }
    fn finishOpenRenderPassesFrom(&self, token: u64) -> usize {
        self.contextBase().finishOpenRenderPassesFrom(token)
    }
    fn clearLastError(&self);
    fn setLastError(&self, message: &str);
    fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle>;
    fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle>;
    fn makeTextureView(&mut self, desc: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
        let desc = *desc;
        let fail = |message: String| {
            self.setLastError(&message);
            None
        };
        let Some(texture) = desc.texture else {
            return fail("makeTextureView: texture is null".into());
        };
        let mips = texture.numMipmaps()?;
        let layers = match texture.r#type()? {
            TextureType::cube => 6,
            TextureType::array2D => texture.depthOrArrayLayers()?,
            _ => 1,
        };
        let desc = match normalizeTextureView(&desc, mips, layers) {
            Ok(desc) => desc,
            Err(error) => return fail(error),
        };
        self.makeTextureViewImpl(&desc)
    }
    fn makeTextureViewImpl(&mut self, desc: &TextureViewDesc<'_>) -> Option<AnyResourceHandle>;
    fn makeSampler(&mut self, desc: &SamplerDesc<'_>) -> Option<AnyResourceHandle>;
    fn makeShaderModule(&mut self, desc: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle>;
    fn makeBindGroupLayout(&mut self, desc: &BindGroupLayoutDesc<'_>) -> Option<AnyResourceHandle>;
    fn makePipeline(
        &mut self,
        desc: &PipelineDesc<'_>,
        outError: Option<&mut String>,
    ) -> Option<AnyResourceHandle>;
    fn makeBindGroup(&mut self, desc: &BindGroupDesc<'_>) -> Option<AnyResourceHandle>;
    fn beginRenderPass(
        &mut self,
        desc: &RenderPassDesc<'_>,
        outError: Option<&mut String>,
    ) -> Option<Box<dyn RenderPassApi>>;
    fn beginFrame(&mut self, descriptor: &FrameDescriptor);
    fn endFrame(&mut self);
    fn waitForGPU(&mut self);
    unsafe fn wrapCanvasTexture(&mut self, canvas: *mut c_void) -> Option<AnyResourceHandle>;
    unsafe fn wrapRiveTexture(
        &mut self,
        texture: *mut c_void,
        width: u32,
        height: u32,
    ) -> Option<AnyResourceHandle>;
    fn shaderTarget(&self) -> ShaderTarget;
    /// Returns `true` when this backend implements asynchronous background
    /// shader/pipeline prewarming via [`Self::prewarmShaderSource`].
    fn supportsShaderPrewarm(&self) -> bool {
        false
    }
    /// Returns `true` when the backend's bounded background prewarm queue can
    /// accept new shader/pipeline work without decoding artifacts only to drop
    /// them under cache pressure.
    fn hasShaderPrewarmCapacity(&self) -> bool {
        self.supportsShaderPrewarm()
    }
    /// Returns `true` when the backend's bounded background prewarm queue can
    /// accept additional speculative (non-active) shader/PSO hints without
    /// evicting higher-priority active entries.
    fn hasSpeculativeShaderPrewarmCapacity(&self) -> bool {
        self.hasShaderPrewarmCapacity()
    }
    /// Monotonic counter incremented whenever the backend's bounded background
    /// shader/PSO prewarm cache evicts a cached library or pipeline entry.
    /// Callers that memoize prewarm admission per context compare against this
    /// generation so evicted entries can be re-admitted before warm draws.
    fn shaderPrewarmEvictionGeneration(&self) -> u64 {
        0
    }
    /// Schedules asynchronous background pre-compilation of raw backend shader
    /// source bytes (and an optional canonical render pipeline hint) when
    /// supported by the backend. Returns `true` when the request was admitted
    /// (or is already cached/in-flight/permanently failed) and `false` when
    /// declined (e.g. backend unsupported or bounded cache slots are currently
    /// full with in-flight work, so callers may retry on a later frame).
    fn prewarmShaderSource(
        &mut self,
        _code: &[u8],
        _pipeline_hint: Option<&ShaderPrewarmPipelineHint>,
    ) -> bool {
        false
    }
}

// Backend-agnostic Ore graphics context.
//
// Held only via std::unique_ptr<Context>. Concrete subclasses live in
// per-backend headers and own the GPU-API state and dispatch:
//
//   ore_context_metal.hpp    → ContextMetal::Make(id<MTLDevice>,
//                                                 id<MTLCommandQueue>)
//   ore_context_gl.hpp       → ContextGL::Make()
//   ore_context_d3d11.hpp    → ContextD3D11::Make(ID3D11Device*,
//                                                 ID3D11DeviceContext*)
//   ore_context_d3d12.hpp    → ContextD3D12::Make(ID3D12Device*,
//                                                 ID3D12CommandQueue*)
//   ore_context_wgpu.hpp     → ContextWGPU::Make(wgpu::Device, wgpu::Queue,
//                                                wgpu::BackendType)
//   ore_context_vulkan.hpp   → ContextVulkan::Make(VkInstance, ...,
//   VmaAllocator,
//                                                  PFN_vkGetInstanceProcAddr)
//
// Backend-specific public methods (the typed external-CL beginFrame
// overloads, Vulkan render-pass cache lookup, WGPU GLES detection, etc.)
// live on the per-backend subclasses, not on this base — so this header
// pulls in no GPU-API headers and stays free of #ifdef branches.
//
// To call a backend-specific method, hold the subclass type at the call
// site (the subclass `Make` factory returns std::unique_ptr<Subclass>,
// which converts implicitly to std::unique_ptr<Context> for cross-backend
// use). Code that only needs the cross-backend API takes Context*.
#[derive(Default)]
struct InternedLayouts {
    index: HashMap<u64, u32>,
    values: Vec<AnyResourceHandle>,
}

#[derive(Default)]
struct SharedContextCaches {
    slots: HashMap<std::any::TypeId, Rc<dyn std::any::Any>>,
}

pub struct Context {
    // Strong layout and pipeline-cache references shared by projections of this
    // same context. Drop these before the resource manager/state and recording buffers.
    internedLayouts: Rc<RefCell<InternedLayouts>>,
    sharedCaches: Rc<RefCell<SharedContextCaches>>,
    pub(crate) state: Arc<ContextState>,
    pub(crate) openRenderPasses: Rc<OpenRenderPassRegistry>,
    ownsOpenRenderPasses: bool,
    deferredRecording: Rc<Cell<bool>>,
    renderTarget: Rc<RefCell<Option<RenderTargetInfo>>>,
    pendingFrame: crate::ore_cmd::ore_command_buffer::SharedOreCommandBuffer,
}

impl Context {
    pub fn clearGpuPassTimings(&self) {
        self.state.clearGpuPassTimings();
    }
    pub fn gpuProfiling(&self) -> bool {
        self.state.gpuProfiling()
    }
    pub fn setGpuProfiling(&self, on: bool) {
        self.state.setGpuProfiling(on);
    }
    pub fn gpuPassLabel(desc: &RenderPassDesc<'_>) -> String {
        gpuPassLabel(desc)
    }
    pub fn publishGpuPassTimings(&self, rows: &[GpuPassTiming]) {
        self.state.publishGpuPassTimings(rows);
    }
    // A host forwarding owner needs a stable base reference without escaping
    // its native context's RefCell borrow. This projects the same state, not
    // a second backend or independent open-pass registry.
    pub(crate) fn shared_base(&self) -> Self {
        Self {
            internedLayouts: self.internedLayouts.clone(),
            sharedCaches: self.sharedCaches.clone(),
            state: self.state.clone(),
            openRenderPasses: self.openRenderPasses.clone(),
            ownsOpenRenderPasses: false,
            deferredRecording: self.deferredRecording.clone(),
            renderTarget: self.renderTarget.clone(),
            pendingFrame: self.pendingFrame.clone(),
        }
    }

    // public:

    /// Returns a context-scoped shared cache of type `T`, creating it lazily
    /// with `T::default()` on first access. Shared across all forwarding
    /// projections (`shared_base`) of this `Context` and dropped automatically
    /// before `ContextState` when the context tears down.
    pub fn sharedCache<T: 'static + Default>(&self) -> Rc<RefCell<T>> {
        let mut map = self.sharedCaches.borrow_mut();
        let type_id = std::any::TypeId::of::<RefCell<T>>();
        if let Some(existing) = map.slots.get(&type_id)
            && let Ok(typed) = Rc::clone(existing).downcast::<RefCell<T>>()
        {
            return typed;
        }
        let created = Rc::new(RefCell::new(T::default()));
        let erased: Rc<dyn std::any::Any> = created.clone();
        map.slots.insert(type_id, erased);
        created
    }

    /// Drops all context-scoped shared caches (e.g. on device loss or explicit reset).
    pub fn clearSharedCaches(&self) {
        self.sharedCaches.borrow_mut().slots.clear();
    }

    pub fn findInternedBindGroupLayout(&self, layoutId: u64) -> Option<AnyResourceHandle> {
        let map = self.internedLayouts.borrow();
        let &slot = map.index.get(&layoutId)?;
        map.values.get(slot as usize).cloned()
    }

    pub fn internBindGroupLayout(&self, layoutId: u64, layout: AnyResourceHandle) {
        let mut map = self.internedLayouts.borrow_mut();
        if let Some(&slot) = map.index.get(&layoutId) {
            if let Some(existing) = map.values.get_mut(slot as usize) {
                *existing = layout;
                return;
            }
        }
        let slot = map.values.len() as u32;
        map.values.push(layout);
        map.index.insert(layoutId, slot);
    }

    pub fn clearInternedBindGroupLayouts(&self) {
        let mut map = self.internedLayouts.borrow_mut();
        map.index.clear();
        map.values.clear();
    }

    // Context::drop detaches every still-open pass before releasing state.

    // Resource factories. Rust has no pure-virtual member declaration; the
    // complete source signatures remain visible here and are implemented by
    // each backend-specific context translation.
    // virtual rcp<Buffer> makeBuffer(const BufferDesc& desc) = 0;
    // virtual rcp<Texture> makeTexture(const TextureDesc& desc) = 0;
    // virtual rcp<TextureView> makeTextureView(const TextureViewDesc& desc) = 0;
    // virtual rcp<Sampler> makeSampler(const SamplerDesc& desc) = 0;
    // virtual rcp<ShaderModule> makeShaderModule(
    //     const ShaderModuleDesc& desc) = 0;
    // virtual rcp<BindGroupLayout> makeBindGroupLayout(
    //     const BindGroupLayoutDesc& desc) = 0;
    // virtual rcp<Pipeline> makePipeline(const PipelineDesc& desc,
    //                                    std::string* outError = nullptr) = 0;
    // virtual rcp<BindGroup> makeBindGroup(const BindGroupDesc& desc) = 0;
    //
    // Rust spelling of the owning unique_ptr return is
    // `Option<Box<RenderPass>>`; concrete backends retain the source nullable
    // factory result and publish no partial pass on failure.
    // virtual std::unique_ptr<RenderPass> beginRenderPass(
    //     const RenderPassDesc& desc,
    //     std::string* outError = nullptr) = 0;

    // struct FrameDescriptor
    // {
    //     // Because ore is currently imidiate mode, the command buffer must be
    //     // passed in on begin frame instead of end frame.
    //     void* externalCommandBuffer = nullptr;
    //     uint64_t safeFrameNumber;
    //     uint64_t currentFrameNumber;
    // };

    // Rust does not permit nested struct declarations in a struct body. The
    // source nested record is translated as the source-shaped sibling below.

    // virtual void beginFrame(const FrameDescriptor&) = 0;
    // virtual void endFrame() = 0;
    //
    // Block until the most recent endFrame() submission completes on the
    // GPU. Call this before destroying Ore resources (textures, views,
    // pipelines) that were used in the current frame. Not needed if
    // resources stay alive until the next beginFrame(), which waits
    // automatically.
    // virtual void waitForGPU() = 0;
    //
    // The source GPU host pointers are represented as nullable opaque
    // borrows in each concrete backend's wrapper.
    // virtual rcp<TextureView> wrapCanvasTexture(gpu::RenderCanvas* canvas) = 0;
    // virtual rcp<TextureView> wrapRiveTexture(gpu::Texture* gpuTex,
    //                                          uint32_t width,
    //                                          uint32_t height) = 0;
    //
    // Which RSTB shader variant this backend consumes.
    // virtual ShaderTarget shaderTarget() const = 0;

    // ------------------------------------------------------------------------
    // Cross-cutting state and accessors. Non-virtual; live on this base
    // because they are uniform across backends.
    // ------------------------------------------------------------------------

    // const Features& features() const { return m_features; }
    pub fn features(&self) -> Features {
        self.state.features()
    }

    pub fn deferredRecording(&self) -> bool {
        self.deferredRecording.get()
    }
    pub fn setDeferredRecording(&self, deferred: bool) {
        self.deferredRecording.set(deferred);
    }
    pub fn pendingFrame(&self) -> crate::ore_cmd::ore_command_buffer::SharedOreCommandBuffer {
        self.pendingFrame.clone()
    }

    pub(crate) fn features_mut_unpublished(&self) -> MutexGuard<'_, Features> {
        self.state
            .features
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn nextRenderPassToken(&self) -> u64 {
        self.openRenderPasses.nextToken.get()
    }
    pub fn hasOpenRenderPasses(&self) -> bool {
        !self.openRenderPasses.passes.borrow().is_empty()
    }
    pub fn finishOpenRenderPassesFrom(&self, token: u64) -> usize {
        self.openRenderPasses.finishOpenRenderPassesFrom(token)
    }
    pub fn openRenderPassRegistry(&self) -> Rc<OpenRenderPassRegistry> {
        self.openRenderPasses.clone()
    }

    // Last validation error — set by setPipeline() / setBindGroup() when
    // format or layout checks fail. Cleared at beginFrame(). The Lua layer
    // reads this after native calls and fires luaL_error() if non-empty.
    // const std::string& lastError() const { return m_lastError; }
    pub fn lastError(&self) -> String {
        self.state.lastError()
    }

    // void clearLastError() { m_lastError.clear(); }
    pub fn clearLastError(&self) {
        self.state.clearLastError();
    }

    // Populate m_lastError with a printf-style message. Used by factory
    // methods to report construction failures to the Lua layer in lieu of
    // fprintf(stderr) / assert — which either spam the console or abort
    // the process.
    // void setLastError(const char* fmt, ...)
    // #if defined(__GNUC__) || defined(__clang__)
    //     __attribute__((format(printf, 2, 3)))
    // #endif
    // {
    //     va_list args;
    //     va_start(args, fmt);
    //     va_list sizing;
    //     va_copy(sizing, args);
    //     int size = vsnprintf(nullptr, 0, fmt, sizing);
    //     va_end(sizing);
    //     if (size < 0) { va_end(args); m_lastError = fmt; return; }
    //     std::vector<char> buf(static_cast<size_t>(size) + 1);
    //     vsnprintf(buf.data(), buf.size(), fmt, args);
    //     va_end(args);
    //     m_lastError.assign(buf.data(), static_cast<size_t>(size));
    // }
    //
    // C variadic formatting has no direct Rust ABI. The source-shaped
    // translation receives the already formatted message; callers preserve
    // the full formatted source message and publication order at
    // their concrete backend boundary.
    pub fn setLastError(&self, message: impl Into<String>) {
        self.state.setLastError(message);
    }

    // Context(const Context&) = delete;
    // Context& operator=(const Context&) = delete;
    // Context(Context&&) = delete;
    // Context& operator=(Context&&) = delete;
    // Rust's Context has no Clone implementation; ordinary moves remain the
    // only transfer operation for this source-shaped owner.

    // protected:
    // Context(rcp<rive::gpu::GPUResourceManager> manager) :
    //     m_manager(std::move(manager))
    //     {
    // #ifndef NO_GETENV
    //         m_deferredRecording = getenv("RIVE_ORE_DEFER") != nullptr;
    // #endif
    //     }
    pub(crate) fn new(features: Features, manager: Option<GPUResourceManager>) -> Self {
        Self::newWithFinalReleaseDrain(features, manager, ResourceFinalReleaseDrain::new())
    }

    #[doc(hidden)]
    pub(crate) fn newWithFinalReleaseDrain(
        features: Features,
        manager: Option<GPUResourceManager>,
        domainFinalReleases: ResourceFinalReleaseDrain,
    ) -> Self {
        Self {
            internedLayouts: Rc::new(RefCell::new(InternedLayouts::default())),
            sharedCaches: Rc::new(RefCell::new(SharedContextCaches::default())),
            state: ContextState::newWithFinalReleaseDrain(features, manager, domainFinalReleases),
            openRenderPasses: Rc::new(OpenRenderPassRegistry::default()),
            ownsOpenRenderPasses: true,
            deferredRecording: Rc::new(Cell::new(context_env_enabled("RIVE_ORE_DEFER"))),
            renderTarget: Rc::new(RefCell::new(None)),
            pendingFrame: Rc::new(RefCell::new(
                crate::ore_cmd::ore_command_buffer::OreCommandBuffer::default(),
            )),
        }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // A forwarding base shares identity but is not the native Context owner.
        if self.ownsOpenRenderPasses {
            self.openRenderPasses.detach();
        }
    }
}

// The replay device's capabilities carried as data, so a recording thread can
// answer scripts truthfully without holding the device. A host with the real
// context in hand captures it with from(); a host whose device lives on
// another thread or process ships these values across once instead.
#[derive(Clone, Copy)]
pub struct ReplayCaps {
    pub features: Features,
    pub featuresKnown: bool,
    pub shaderTarget: ShaderTarget,
    pub canvasTargetFormat: TextureFormat,
}

impl ReplayCaps {
    pub fn from(real: &dyn ContextApi) -> Self {
        Self {
            features: real.features(),
            featuresKnown: real.featuresKnown(),
            shaderTarget: real.shaderTarget(),
            canvasTargetFormat: real.canvasTargetFormat(),
        }
    }

    // Whether the device about to replay is the one this recording was
    // declared for. A stream recorded against other caps replays the wrong
    // shader variant and canvas format, wrong in ways replay cannot detect.
    pub fn matchesReplayDevice(&self, real: &dyn ContextApi) -> bool {
        self.shaderTarget == real.shaderTarget()
            && self.canvasTargetFormat == real.canvasTargetFormat()
    }
}

impl Default for ReplayCaps {
    fn default() -> Self {
        Self {
            features: Features::default(),
            featuresKnown: false,
            shaderTarget: ShaderTarget::glsl,
            canvasTargetFormat: TextureFormat::rgba8unorm,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetDesc {
    pub width: u32,
    pub height: u32,
    pub format: TextureFormat,
    pub sampleCount: u32,
}
impl Default for TargetDesc {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            format: TextureFormat::rgba8unorm,
            sampleCount: 1,
        }
    }
}
impl TargetDesc {
    pub fn color8(width: u32, height: u32, bgra: bool) -> Self {
        Self {
            width,
            height,
            format: if bgra {
                TextureFormat::bgra8unorm
            } else {
                TextureFormat::rgba8unorm
            },
            sampleCount: 1,
        }
    }
}
/// Projection of the host target, retained only around a replay frame.
#[derive(Clone)]
pub struct RenderTargetInfo {
    pub target: *mut c_void,
    pub width: u32,
    pub height: u32,
    pub owner: Option<Rc<dyn std::any::Any>>,
}

/// Borrowed source RenderCanvas fields across the existing opaque GPU host seam.
#[derive(Clone)]
pub struct CanvasTextureInfo {
    pub canvas: *mut c_void,
    pub texture: *mut c_void,
    pub width: u32,
    pub height: u32,
    pub owner: Option<Rc<dyn std::any::Any>>,
}

#[derive(Clone)]
pub struct CanvasImageInfo {
    pub identity: usize,
    pub width: u32,
    pub height: u32,
    pub owner: Rc<dyn std::any::Any>,
}

// The source nested Context::FrameDescriptor record is emitted as a sibling
// because Rust does not permit nested struct declarations in a struct body.
pub struct FrameDescriptor {
    // Because ore is currently imidiate mode, the command buffer must be
    // passed in on begin frame instead of end frame.
    // void* externalCommandBuffer = nullptr;
    externalCommandBuffer: Option<NonNull<c_void>>,
    // uint64_t safeFrameNumber;
    pub safeFrameNumber: u64,
    // uint64_t currentFrameNumber;
    pub currentFrameNumber: u64,
}

impl FrameDescriptor {
    pub const fn new(safeFrameNumber: u64, currentFrameNumber: u64) -> Self {
        Self {
            externalCommandBuffer: None,
            safeFrameNumber,
            currentFrameNumber,
        }
    }

    /// # Safety
    /// `externalCommandBuffer` must identify the concrete command-buffer type
    /// required by the selected backend, belong to that backend's live device,
    /// and remain valid for the complete begin-frame operation.
    pub const unsafe fn withExternalCommandBuffer(
        externalCommandBuffer: NonNull<c_void>,
        safeFrameNumber: u64,
        currentFrameNumber: u64,
    ) -> Self {
        Self {
            externalCommandBuffer: Some(externalCommandBuffer),
            safeFrameNumber,
            currentFrameNumber,
        }
    }

    /// # Safety
    /// The caller must uphold the backend-specific validity contract recorded
    /// by `withExternalCommandBuffer` before interpreting or using the pointer.
    pub unsafe fn externalCommandBuffer(&self) -> Option<NonNull<c_void>> {
        self.externalCommandBuffer
    }
}

/// Exact raw ABI adapter for the source-nested
/// `Context::FrameDescriptor`. The safe record above deliberately uses
/// `Option<NonNull<_>>`; only this boundary is `repr(C)` and preserves the
/// authored nullable thin pointer followed by the two `uint64_t` fields.
pub mod raw_abi {
    use super::FrameDescriptor as SafeFrameDescriptor;
    use core::ffi::c_void;
    use core::ptr::NonNull;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct FrameDescriptor {
        pub externalCommandBuffer: *mut c_void,
        pub safeFrameNumber: u64,
        pub currentFrameNumber: u64,
    }

    impl FrameDescriptor {
        /// Convert the source ABI record to the safe Rust view. This is
        /// unsafe because a non-null command-buffer pointer must remain valid
        /// under the backend-specific begin-frame contract.
        pub unsafe fn borrow(&self) -> SafeFrameDescriptor {
            match NonNull::new(self.externalCommandBuffer) {
                Some(command_buffer) => unsafe {
                    SafeFrameDescriptor::withExternalCommandBuffer(
                        command_buffer,
                        self.safeFrameNumber,
                        self.currentFrameNumber,
                    )
                },
                None => SafeFrameDescriptor::new(self.safeFrameNumber, self.currentFrameNumber),
            }
        }

        pub fn from_safe(descriptor: &SafeFrameDescriptor) -> Self {
            Self {
                externalCommandBuffer: unsafe { descriptor.externalCommandBuffer() }
                    .map_or(core::ptr::null_mut(), NonNull::as_ptr),
                safeFrameNumber: descriptor.safeFrameNumber,
                currentFrameNumber: descriptor.currentFrameNumber,
            }
        }
    }
}

// ============================================================================
// RenderPass inline helpers — defined here rather than in ore_render_pass.hpp
// because they depend on Pipeline::desc() / TextureView::texture()->format(),
// which are pulled in by this header's full set of Ore includes.
// ============================================================================

// inline void RenderPass::populateAttachmentMetadata(const RenderPassDesc& desc)
impl RenderPass {
    pub fn storeBindGroup(
        &mut self,
        groupIndex: u32,
        group: Option<&AnyResourceHandle>,
        offsets: Option<&[u32]>,
        offsetCount: u32,
    ) {
        self.m_boundGroups[groupIndex as usize] = group.cloned();
        let count = offsetCount.min(super::ore_types_hpp::kMaxDynamicOffsets);
        self.m_groupOffsetCounts[groupIndex as usize] = count;
        if count > 0 {
            self.m_groupOffsets[groupIndex as usize][..count as usize]
                .copy_from_slice(&offsets.expect("dynamic offsets")[..count as usize]);
        }
        self.m_unappliedGroups |= 1u8 << groupIndex;
    }
    pub fn movedGroups(
        &self,
        previous: Option<&super::ore_pipeline_hpp::Pipeline>,
        next: &super::ore_pipeline_hpp::Pipeline,
    ) -> u8 {
        if previous.is_some_and(|p| std::ptr::eq(p, next)) {
            return 0;
        }
        let mut moved = 0;
        for g in 0..super::ore_types_hpp::kMaxBindGroups as usize {
            if self.m_boundGroups[g].is_some()
                && previous.is_none_or(|p| p.m_groupSlots[g] != next.m_groupSlots[g])
            {
                moved |= 1u8 << g;
            }
        }
        moved
    }
    pub fn populateAttachmentMetadata(&mut self, desc: &RenderPassDesc<'_>) {
        // m_colorCount = desc.colorCount;
        self.m_colorCount = desc.colorCount;
        // for (uint32_t i = 0; i < desc.colorCount; ++i)
        for i in 0..desc.colorCount {
            // TextureView* view = desc.colorAttachments[i].view;
            let Some(view) = desc.colorAttachments[i as usize].view else {
                continue;
            };
            let Some(view) = view.textureViewBase() else {
                continue;
            };
            // if (!view || !view->texture())
            let Some(texture) = view.textureOption() else {
                continue;
            };
            let Some(format) = texture.format() else {
                continue;
            };
            // m_colorFormats[i] = view->texture()->format();
            self.m_colorFormats[i as usize] = format;
            // m_sampleCount = view->texture()->sampleCount();
            self.m_sampleCount = texture.sampleCount().expect("Texture source projection");
        }
        // if (desc.depthStencil.view && desc.depthStencil.view->texture())
        if let Some(view) = desc.depthStencil.view
            && let Some(view) = view.textureViewBase()
            && let Some(texture) = view.textureOption()
            && let Some(format) = texture.format()
        {
            // m_depthFormat = desc.depthStencil.view->texture()->format();
            self.m_depthFormat = format;
            // m_hasDepth = true;
            self.m_hasDepth = true;
            // If no colour attachments drove sampleCount, take it from depth.
            // if (desc.colorCount == 0)
            if desc.colorCount == 0 {
                // m_sampleCount = desc.depthStencil.view->texture()->sampleCount();
                self.m_sampleCount = texture.sampleCount().expect("Texture source projection");
            }
        }
    }

    // inline bool RenderPass::checkPipelineCompat(const Pipeline* pipeline) const
    pub(crate) fn checkPipelineCompat(&self, pipeline: Option<&Pipeline>) -> bool {
        // if (!pipeline)
        let Some(pipeline) = pipeline else {
            return true;
        };
        // const PipelineDesc& pd = pipeline->desc();
        let pd = pipeline.desc();

        // if (pd.colorCount != m_colorCount)
        if pd.colorCount != self.m_colorCount {
            if let Some(context) = self.m_context.upgrade() {
                context.setLastError(format!(
                    "setPipeline: pipeline has {} color targets but render pass was begun with {}",
                    pd.colorCount, self.m_colorCount
                ));
            }
            return false;
        }
        // for (uint32_t i = 0; i < m_colorCount; ++i)
        for i in 0..self.m_colorCount {
            // if (pd.colorTargets[i].format != m_colorFormats[i])
            if pd.colorTargets[i as usize].format != self.m_colorFormats[i as usize] {
                if let Some(context) = self.m_context.upgrade() {
                    context.setLastError(format!(
                        "setPipeline: color target {} format mismatch (pipeline={}, pass={})",
                        i,
                        pd.colorTargets[i as usize].format as u8,
                        self.m_colorFormats[i as usize] as u8
                    ));
                }
                return false;
            }
        }
        // if (pd.sampleCount != m_sampleCount)
        if pd.sampleCount != self.m_sampleCount {
            if let Some(context) = self.m_context.upgrade() {
                context.setLastError(format!(
                    "setPipeline: sample count mismatch (pipeline={}, pass={})",
                    pd.sampleCount, self.m_sampleCount
                ));
            }
            return false;
        }
        // DepthStencilState::format == rgba8unorm is the "no depth" sentinel
        // (see ore_types.hpp:443). Treat that as "pipeline has no depth."
        // const bool pipelineHasDepth =
        //     pd.depthStencil.format != TextureFormat::rgba8unorm;
        let pipelineHasDepth = pd.depthStencil.format != TextureFormat::rgba8unorm;
        // if (pipelineHasDepth != m_hasDepth)
        if pipelineHasDepth != self.m_hasDepth {
            if let Some(context) = self.m_context.upgrade() {
                context.setLastError(format!(
                    "setPipeline: depth attachment {} (pipeline={}, pass={})",
                    if pipelineHasDepth {
                        "pipeline expects depth but pass has none"
                    } else {
                        "pipeline has no depth but pass provides it"
                    },
                    pipelineHasDepth as i32,
                    self.m_hasDepth as i32
                ));
            }
            return false;
        }
        // if (pipelineHasDepth && pd.depthStencil.format != m_depthFormat)
        if pipelineHasDepth && pd.depthStencil.format != self.m_depthFormat {
            if let Some(context) = self.m_context.upgrade() {
                context.setLastError(format!(
                    "setPipeline: depth format mismatch (pipeline={}, pass={})",
                    pd.depthStencil.format as u8, self.m_depthFormat as u8
                ));
            }
            return false;
        }
        // return true;
        true
    }
}

// } // namespace rive::ore
#[cfg(all(test, all(target_vendor = "apple", feature = "metal-backend")))]
mod tests {
    use super::*;
    use crate::gpu_resource::GPUResourceManagerOwner;
    use crate::ore_cmd::{
        ore_command_buffer::OreCommandBuffer, ore_render_pass_recording::RenderPassRecording,
    };

    #[test]
    fn error_state_is_replaced_and_cleared_explicitly() {
        let owner = GPUResourceManagerOwner::new();
        let state = ContextState::new(Features::default(), Some(owner.manager()));
        state.setLastError("previous failure");
        assert_eq!(state.lastError(), "previous failure");
        state.setLastError("next failure");
        assert_eq!(state.lastError(), "next failure");
        let compiler_log = "compiler output λ\n".repeat(200);
        state.setLastError(compiler_log.clone());
        assert_eq!(state.lastError(), compiler_log);
        state.clearLastError();
        assert_eq!(state.lastError(), "");
        let manager = state.manager().expect("manager");
        assert_eq!(manager.safeFrameNumber(), 0);
        assert_eq!(manager.currentFrameNumber(), 0);
        owner.shutdown();
    }

    #[test]
    fn open_pass_is_weakly_held_and_finished_at_most_once() {
        let context = Context::new(Features::default(), None);
        let pass = RenderPassRecording::new(
            Some(&context),
            Rc::new(RefCell::new(OreCommandBuffer::default())),
            &RenderPassDesc::default(),
        );
        let weak = pass.activeToken();
        assert_eq!(context.finishOpenRenderPassesFrom(0), 1);
        assert!(weak.upgrade().expect("live pass").isFinished());
        assert_eq!(context.finishOpenRenderPassesFrom(0), 0);
        assert!(weak.upgrade().expect("live pass").isFinished());

        drop(pass);
        assert!(weak.upgrade().is_none(), "context must not own the pass");
        assert_eq!(context.finishOpenRenderPassesFrom(0), 0);
    }

    #[test]
    fn shader_target_values_preserve_the_rstb_wire_format_gap() {
        assert_eq!(ShaderTarget::wgsl as u8, 0);
        assert_eq!(ShaderTarget::msl as u8, 2);
        assert_eq!(ShaderTarget::spirv as u8, 5);
    }
}

pub fn normalizeTextureView<'a>(
    desc: &TextureViewDesc<'a>,
    mips: u32,
    layers: u32,
) -> Result<TextureViewDesc<'a>, String> {
    let mut desc = *desc;
    if desc.baseMipLevel >= mips {
        return Err(format!(
            "makeTextureView: baseMipLevel {} exceeds {} levels",
            desc.baseMipLevel, mips
        ));
    }
    if desc.baseLayer >= layers {
        return Err(format!(
            "makeTextureView: baseLayer {} exceeds {} layers",
            desc.baseLayer, layers
        ));
    }
    if desc.mipCount == 0 {
        desc.mipCount = mips - desc.baseMipLevel;
    }
    if desc.layerCount == 0 {
        desc.layerCount = layers - desc.baseLayer;
    }
    if desc.mipCount > mips - desc.baseMipLevel {
        return Err(format!(
            "makeTextureView: mip range [{}, {}) exceeds {} levels",
            desc.baseMipLevel,
            desc.baseMipLevel.wrapping_add(desc.mipCount),
            mips
        ));
    }
    if desc.layerCount > layers - desc.baseLayer {
        return Err(format!(
            "makeTextureView: layer range [{}, {}) exceeds {} layers",
            desc.baseLayer,
            desc.baseLayer.wrapping_add(desc.layerCount),
            layers
        ));
    }

    Ok(desc)
}
