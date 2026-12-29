//! renderer/ore/cmd/ore_deferred_context.hpp at e3c5dec2.
#![allow(non_snake_case)]
use crate::deferred::cmd::foreign_image_registry::ForeignImageRegistry;
use nux_ore_metal::cmd::{
    id_allocator::{Allocation, IdAllocator},
    live_recorder_registry::{register_recorder, unregister_recorder},
};
use nux_ore_metal::ore_cmd::{
    ore_command_buffer::{OreCommandBuffer, SharedIdAllocator, SharedOreCommandBuffer},
    ore_commands::{packTargetSize, WrapCanvasViewMode},
    ore_creation_observer::creationObserver,
    ore_deferred_resource::*,
    ore_handle::{INVALID_HANDLE, REAL_RESOURCE_FLAG, REAL_RESOURCE_MASK},
    ore_make_recording::*,
    ore_make_replay::OreResident,
    ore_render_pass_recording::RenderPassRecording,
    ore_replay::replayOreStream,
};
use nux_ore_metal::{
    context::{
        CanvasImageInfo, CanvasTextureInfo, Context, ContextApi, FrameDescriptor, ReplayCaps,
        ShaderTarget, TargetDesc,
    },
    gpu_resource::{AnyResourceHandle, ResourceHandle},
    render_pass::RenderPassApi,
    types::*,
};
use nux_render_api::{OreContextHandle, RenderCanvasHandle, RenderImage};
use std::{
    cell::{Ref, RefCell},
    collections::HashMap,
    ffi::c_void,
    rc::{Rc, Weak},
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct RealResources {
    ids: HashMap<usize, u32>,
    objects: Vec<AnyResourceHandle>,
}
impl RealResources {
    fn handleFor(&mut self, r: &AnyResourceHandle) -> u32 {
        let key = r.allocation_identity();
        if let Some(h) = self.ids.get(&key) {
            return *h;
        }
        assert!(self.objects.len() <= REAL_RESOURCE_MASK as usize);
        let h = REAL_RESOURCE_FLAG | self.objects.len() as u32;
        self.objects.push(r.clone());
        self.ids.insert(key, h);
        h
    }
}
pub struct DeferredOreContext {
    base: Context,
    // What the recording answers about the replay device; the only capability
    // source. `real` exists solely for the sessionless GM wrap fallback.
    caps: ReplayCaps,
    real: Option<Weak<RefCell<dyn ContextApi>>>,
    render: SharedOreCommandBuffer,
    ids: SharedIdAllocator,
    realResources: Rc<RefCell<RealResources>>,
    canvasIdProvider: Option<Box<dyn FnMut(RenderCanvasHandle) -> u32>>,
    canvasRegistry: Option<Rc<RefCell<ForeignImageRegistry>>>,
    target: TargetDesc,
    targetView: Option<AnyResourceHandle>,
    targetWrapped: bool,
    targetDrawn: bool,
    targetHidden: bool,
    exposesTarget: bool,
}
pub struct StreamBytes {
    pub commands: usize,
    pub blobs: usize,
}
impl StreamBytes {
    pub fn total(&self) -> usize {
        self.commands + self.blobs
    }
}
impl DeferredOreContext {
    #[cfg(test)]
    pub(super) fn assertExclusiveTeardownFixture(&self) {
        assert!(
            self.real.is_none() && self.canvasIdProvider.is_none() && self.canvasRegistry.is_none()
        );
        assert!(!self.base.hasOpenRenderPasses());
        assert_eq!(Rc::strong_count(&self.render), 1);
        assert_eq!(Rc::weak_count(&self.render), 0);
        assert_eq!(Rc::strong_count(&self.realResources), 2);
        assert_eq!(Rc::weak_count(&self.realResources), 0);
        assert!(self.realResources.borrow().objects.is_empty());
        assert!(self.render.borrow().keepAlive().is_empty());
        let pending = self.base.pendingFrame();
        assert_eq!(Rc::strong_count(&pending), 2);
        assert_eq!(Rc::weak_count(&pending), 0);
    }
    // Capability-only construction: recording holds no device.
    pub fn new(caps: ReplayCaps) -> Self {
        Self::withReal(caps, None)
    }
    // A host that also passes the real context keeps the sessionless GM wrap
    // fallback; every capability answer still comes from `caps`.
    pub fn withReal(caps: ReplayCaps, real: Option<OreContextHandle>) -> Self {
        let realResources = Rc::new(RefCell::new(RealResources::default()));
        let resources = realResources.clone();
        let mut render = OreCommandBuffer::default();
        render.realHandleProvider = Some(Box::new(move |r| resources.borrow_mut().handleFor(r)));
        render.bindRecordingThread();
        let render = Rc::new(RefCell::new(render));
        let ids = Arc::new(Mutex::new(IdAllocator::default()));
        register_recorder(render.borrow().recorderIdentity());
        register_recorder(Arc::as_ptr(&ids) as usize);
        let out = Self {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            caps,
            real: real.as_ref().map(Rc::downgrade),
            render,
            ids,
            realResources,
            canvasIdProvider: None,
            canvasRegistry: None,
            target: TargetDesc::default(),
            targetView: None,
            targetWrapped: false,
            targetDrawn: false,
            targetHidden: true,
            exposesTarget: true,
        };
        out.adoptCapsFeatures();
        out
    }
    pub fn fromReal(real: Option<OreContextHandle>) -> Self {
        let caps = real
            .as_ref()
            .map(|real| ReplayCaps::from(&*real.borrow()))
            .unwrap_or_default();
        Self::withReal(caps, real)
    }
    fn real(&self) -> Option<OreContextHandle> {
        self.real.as_ref().and_then(Weak::upgrade)
    }
    fn alloc(&self) -> Allocation {
        self.ids
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .alloc()
    }
    fn adoptCapsFeatures(&self) {
        if self.caps.featuresKnown {
            nux_ore_metal::context_backend_set_features(&self.base, self.caps.features);
        }
    }
    pub fn bindReal(&mut self, real: Option<OreContextHandle>) {
        self.real = real.as_ref().map(Rc::downgrade);
        if let Some(real) = real {
            self.bindCaps(ReplayCaps::from(&*real.borrow()));
        }
    }
    // Descriptor form of the late bind, for hosts whose device lives on
    // another thread or process and only its capabilities travel.
    pub fn bindCaps(&mut self, caps: ReplayCaps) {
        let late = !self.caps.featuresKnown && caps.featuresKnown;
        if late {
            self.checkUnboundAssumptions(&caps);
        }
        self.caps = caps;
        self.adoptCapsFeatures();
    }
    pub fn caps(&self) -> &ReplayCaps {
        &self.caps
    }
    fn checkUnboundAssumptions(&self, incoming: &ReplayCaps) {
        if incoming.shaderTarget != self.caps.shaderTarget {
            eprintln!(
                "rive deferred: TRIPWIRE late bound backend consumes shader target {}, but recording already loaded {}",
                incoming.shaderTarget as u8, self.caps.shaderTarget as u8
            );
            debug_assert!(false, "late bind changed the recorded shader target");
        }
        if incoming.canvasTargetFormat != self.caps.canvasTargetFormat {
            eprintln!(
                "rive deferred: TRIPWIRE late bound backend allocates canvases as format {}, but recording already reserved canvas views as {}",
                incoming.canvasTargetFormat as u8, self.caps.canvasTargetFormat as u8
            );
            debug_assert!(false, "late bind changed the recorded canvas format");
        }
    }
    pub fn setCanvasIdProvider(
        &mut self,
        provider: Option<Box<dyn FnMut(RenderCanvasHandle) -> u32>>,
    ) {
        self.canvasIdProvider = provider;
    }
    pub fn setCanvasRegistry(&mut self, registry: Option<Rc<RefCell<ForeignImageRegistry>>>) {
        self.canvasRegistry = registry;
    }
    pub fn stream(&self) -> SharedOreCommandBuffer {
        self.render.clone()
    }
    pub fn streamBytes(&self) -> StreamBytes {
        let stream = self.render.borrow();
        StreamBytes {
            commands: stream.command_bytes().len(),
            blobs: stream.blob_bytes().len(),
        }
    }
    pub fn realResources(&self) -> Ref<'_, [AnyResourceHandle]> {
        Ref::map(self.realResources.borrow(), |r| r.objects.as_slice())
    }
    pub fn handleFor(&self, r: Option<&AnyResourceHandle>) -> u32 {
        let Some(r) = r else {
            return INVALID_HANDLE;
        };
        if let Some(d) = deferredResource(r) {
            if d.recordsInto(&self.render) {
                return d.clientHandle();
            }
        }
        self.realResources.borrow_mut().handleFor(r)
    }
    pub fn resetFrame(&mut self) {
        self.base.finishOpenRenderPassesFrom(0);
        self.render.borrow_mut().reset();
        self.targetWrapped = false;
        self.targetDrawn = false;
        self.render.borrow_mut().drainDestroysAtReset();
        let mut real = self.realResources.borrow_mut();
        real.ids.clear();
        real.objects.clear();
    }
    // Drain queued destroys into the stream without ending the frame.
    pub fn drain_pending_destroys(&mut self) {
        self.render.borrow_mut().drainDestroys();
    }
    pub fn replayFrame(
        &self,
        realCtx: &mut dyn ContextApi,
        table: &mut OreResident,
        canvasAt: &mut dyn FnMut(u32) -> Option<CanvasTextureInfo>,
    ) {
        debug_assert!(
            !self.caps.featuresKnown || self.caps.matchesReplayDevice(realCtx),
            "replay device does not match declared caps"
        );
        let stream = self.render.borrow();
        replayOreStream(
            realCtx,
            stream.command_bytes(),
            stream.blob_bytes(),
            table,
            &mut |h| {
                self.realResources
                    .borrow()
                    .objects
                    .get((h & REAL_RESOURCE_MASK) as usize)
                    .cloned()
            },
            canvasAt,
            &mut |_| None,
        );
    }
    pub fn replay(&self, realCtx: &mut dyn ContextApi) {
        self.replayFrame(realCtx, &mut OreResident::default(), &mut |_| None);
    }
    pub fn makeReservedCanvasView(
        &self,
        id: u32,
        generation: u32,
        width: u32,
        height: u32,
    ) -> AnyResourceHandle {
        self.makeProxyView(
            id,
            generation,
            width,
            height,
            self.caps.canvasTargetFormat,
            1,
            false,
        )
    }
    fn makeProxyView(
        &self,
        id: u32,
        generation: u32,
        width: u32,
        height: u32,
        format: TextureFormat,
        sampleCount: u32,
        hostTarget: bool,
    ) -> AnyResourceHandle {
        let desc = TextureDesc {
            width,
            height,
            format,
            r#type: TextureType::texture2D,
            renderTarget: true,
            numMipmaps: 1,
            sampleCount,
            ..Default::default()
        };
        let texture =
            ResourceHandle::new_texture(None, DeferredTexture::new(0, 0, None, None, &desc))
                .erase();
        let view = TextureViewDesc {
            texture: Some(&texture),
            dimension: TextureViewDimension::texture2D,
            baseMipLevel: 0,
            mipCount: 1,
            baseLayer: 0,
            layerCount: 1,
            ..Default::default()
        };
        let mut proxy = DeferredTextureView::new(
            id,
            generation,
            Some(&self.render),
            Some(&self.ids),
            Some(texture.clone()),
            &view,
        );
        proxy.hostTarget = hostTarget;
        ResourceHandle::new(None, proxy).erase()
    }
    pub fn setTarget(&mut self, desc: TargetDesc) {
        self.targetHidden = desc.width == 0;
        if !self.targetHidden && desc != self.target {
            self.target = desc;
            self.targetView = None;
        }
    }
    pub fn targetDrawn(&self) -> bool {
        self.targetDrawn
    }
    // Set before scripts init, which is when they decide on a fallback.
    pub fn setExposesTarget(&mut self, exposes: bool) {
        self.exposesTarget = exposes;
    }
    pub fn drawnTargetSize(&self) -> u32 {
        if self.targetDrawn {
            packTargetSize(self.target.width, self.target.height)
        } else {
            0
        }
    }
    fn recordWrapTargetView(&mut self) {
        let view = self
            .targetView
            .as_ref()
            .unwrap()
            .downcast_ref::<DeferredTextureView>()
            .unwrap();
        recordWrapCanvasView(
            &mut self.render.borrow_mut(),
            view.clientHandle(),
            view.generation(),
            packTargetSize(self.target.width, self.target.height),
            WrapCanvasViewMode::targetView,
        );
        self.targetWrapped = true;
    }
}
impl Drop for DeferredOreContext {
    fn drop(&mut self) {
        unregister_recorder(self.render.borrow().recorderIdentity());
        unregister_recorder(Arc::as_ptr(&self.ids) as usize);
        self.render.borrow_mut().drainDestroys();
    }
}
impl ContextApi for DeferredOreContext {
    fn exposesTarget(&self) -> bool {
        self.exposesTarget
    }
    fn targetDrawn(&self) -> bool {
        self.targetDrawn
    }
    fn targetView(&mut self) -> Option<AnyResourceHandle> {
        if self.targetHidden {
            return None;
        }
        if self.targetView.is_none() {
            let a = self.alloc();
            self.targetView = Some(self.makeProxyView(
                a.id,
                a.generation,
                self.target.width,
                self.target.height,
                self.target.format,
                self.target.sampleCount,
                true,
            ));
            self.recordWrapTargetView();
        }
        self.targetView.clone()
    }
    fn contextBase(&self) -> &Context {
        &self.base
    }
    fn isRecording(&self) -> bool {
        true
    }
    fn keepWithRecording(&self, owner: Rc<dyn std::any::Any>) {
        self.render.borrow_mut().keep(owner);
    }
    fn featuresKnown(&self) -> bool {
        self.caps.featuresKnown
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
    fn setLastError(&self, message: &str) {
        self.base.setLastError(message);
    }
    fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
        let a = self.alloc();
        recordMakeBuffer(&mut self.render.borrow_mut(), a.id, a.generation, desc);
        Some(
            ResourceHandle::new_buffer(
                None,
                DeferredBuffer::new(
                    a.id,
                    a.generation,
                    Some(&self.render),
                    Some(&self.ids),
                    desc.size,
                    desc.usage,
                ),
            )
            .erase(),
        )
    }
    fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
        let a = self.alloc();
        recordMakeTexture(&mut self.render.borrow_mut(), a.id, a.generation, desc);
        Some(
            ResourceHandle::new_texture(
                None,
                DeferredTexture::new(
                    a.id,
                    a.generation,
                    Some(&self.render),
                    Some(&self.ids),
                    desc,
                ),
            )
            .erase(),
        )
    }
    fn makeTextureViewImpl(&mut self, desc: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
        let a = self.alloc();
        let texture = self.handleFor(desc.texture);
        recordMakeTextureView(
            &mut self.render.borrow_mut(),
            a.id,
            a.generation,
            desc,
            texture,
        );
        Some(
            ResourceHandle::new(
                None,
                DeferredTextureView::new(
                    a.id,
                    a.generation,
                    Some(&self.render),
                    Some(&self.ids),
                    desc.texture.cloned(),
                    desc,
                ),
            )
            .erase(),
        )
    }
    fn makeSampler(&mut self, desc: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
        let a = self.alloc();
        recordMakeSampler(&mut self.render.borrow_mut(), a.id, a.generation, desc);
        nux_ore_metal::sampler::describedSampler(
            Some(
                ResourceHandle::new(
                    None,
                    DeferredSampler::new(a.id, a.generation, Some(&self.render), Some(&self.ids)),
                )
                .erase(),
            ),
            desc,
        )
    }
    fn makeShaderModule(&mut self, desc: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
        let a = self.alloc();
        recordMakeShaderModule(&mut self.render.borrow_mut(), a.id, a.generation, desc);
        let mut obj =
            DeferredShaderModule::new(a.id, a.generation, Some(&self.render), Some(&self.ids));
        if desc.bindingMapBytes.is_some() && desc.bindingMapSize > 0 {
            obj.base.applyBindingMapFromDesc(desc);
        }
        let obj = ResourceHandle::new(None, obj).erase();
        if let Some(observer) = creationObserver() {
            observer.onShaderModule(&obj, desc);
        }
        Some(obj)
    }
    fn makeBindGroupLayout(&mut self, desc: &BindGroupLayoutDesc<'_>) -> Option<AnyResourceHandle> {
        let a = self.alloc();
        recordMakeBindGroupLayout(&mut self.render.borrow_mut(), a.id, a.generation, desc);
        let layout = ResourceHandle::new(
            None,
            DeferredBindGroupLayout::new(
                a.id,
                a.generation,
                Some(&self.render),
                Some(&self.ids),
                desc,
            ),
        )
        .erase();
        if let Some(observer) = creationObserver() {
            observer.onBindGroupLayout(&layout, desc);
        }
        Some(layout)
    }
    fn makePipeline(
        &mut self,
        desc: &PipelineDesc<'_>,
        outError: Option<&mut String>,
    ) -> Option<AnyResourceHandle> {
        let mut error = String::new();
        if !nux_ore_metal::bind_group_layout::validateStageLimits(
            desc.bindGroupLayouts,
            desc.bindGroupLayoutCount,
            Some(&mut error),
        ) {
            self.setLastError(&format!("makePipeline: {error}"));
            if let Some(outError) = outError {
                *outError = error;
            }
            return None;
        }
        let bgls: Vec<_> = desc.bindGroupLayouts.unwrap_or(&[])
            [..desc.bindGroupLayoutCount as usize]
            .iter()
            .map(|r| self.handleFor(*r))
            .collect();
        let a = self.alloc();
        let vertex = self.handleFor(desc.vertexModule);
        let fragment = self.handleFor(desc.fragmentModule);
        recordMakePipeline(
            &mut self.render.borrow_mut(),
            a.id,
            a.generation,
            desc,
            vertex,
            fragment,
            &bgls,
        );
        let pipeline = ResourceHandle::new(
            None,
            DeferredPipeline::new(
                a.id,
                a.generation,
                Some(&self.render),
                Some(&self.ids),
                desc,
            )?,
        )
        .erase();
        if let Some(observer) = creationObserver() {
            observer.onPipeline(&pipeline, desc);
        }
        Some(pipeline)
    }
    fn makeBindGroup(&mut self, desc: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
        // Rust descriptors carry bounded slices rather than unchecked C++
        // arrays. Keep the existing count admission before inspecting them;
        // valid descriptors retain upstream's target-view-first error order.
        if desc.uboCount as usize > desc.ubos.len()
            || desc.textureCount as usize > desc.textures.len()
            || desc.samplerCount as usize > desc.samplers.len()
        {
            let mut error = String::new();
            nux_ore_metal::bind_group_layout::validateBindGroupDesc(desc, Some(&mut error));
            self.setLastError(&format!("makeBindGroup: {error}"));
            return None;
        }
        for entry in &desc.textures[..desc.textureCount as usize] {
            if entry
                .view
                .and_then(|view| view.downcast_ref::<DeferredTextureView>())
                .is_some_and(|view| view.hostTarget)
            {
                self.setLastError("makeBindGroup: the target view cannot be sampled");
                return None;
            }
        }
        // Replay cannot reach the script, so the range check runs here.
        let mut error = String::new();
        if !nux_ore_metal::bind_group_layout::validateBindGroupDesc(desc, Some(&mut error)) {
            self.setLastError(&format!("makeBindGroup: {error}"));
            return None;
        }
        let ubos: Vec<_> = desc.ubos[..desc.uboCount as usize]
            .iter()
            .map(|e| self.handleFor(e.buffer))
            .collect();
        let mut texs = Vec::with_capacity(desc.textureCount as usize);
        for entry in &desc.textures[..desc.textureCount as usize] {
            texs.push(self.handleFor(entry.view));
        }
        let samps: Vec<_> = desc.samplers[..desc.samplerCount as usize]
            .iter()
            .map(|e| self.handleFor(e.sampler))
            .collect();
        let a = self.alloc();
        let layout = self.handleFor(desc.layout);
        recordMakeBindGroup(
            &mut self.render.borrow_mut(),
            a.id,
            a.generation,
            desc,
            layout,
            &ubos,
            &texs,
            &samps,
        );
        let group = ResourceHandle::new(
            None,
            DeferredBindGroup::new(
                a.id,
                a.generation,
                Some(&self.render),
                Some(&self.ids),
                desc,
            ),
        )
        .erase();
        if let Some(observer) = creationObserver() {
            observer.onBindGroup(&group, desc);
        }
        Some(group)
    }
    fn beginRenderPass(
        &mut self,
        desc: &RenderPassDesc<'_>,
        _outError: Option<&mut String>,
    ) -> Option<Box<dyn RenderPassApi>> {
        let mut drawsTarget = false;
        for attachment in &desc.colorAttachments[..desc.colorCount as usize] {
            for view in [attachment.view, attachment.resolveTarget]
                .into_iter()
                .flatten()
            {
                let Some(deferred) = view.downcast_ref::<DeferredTextureView>() else {
                    continue;
                };
                if !deferred.hostTarget {
                    continue;
                }
                if self.targetView.as_ref().is_none_or(|current| {
                    current.allocation_identity() != view.allocation_identity()
                }) {
                    self.setLastError("beginRenderPass: stale target view");
                    return None;
                }
                if self.targetHidden {
                    return None;
                }
                drawsTarget = true;
            }
        }
        if drawsTarget && !self.targetWrapped {
            self.recordWrapTargetView();
        }
        self.targetDrawn |= drawsTarget;
        Some(Box::new(RenderPassRecording::new(
            Some(&self.base),
            self.render.clone(),
            desc,
        )))
    }
    fn beginFrame(&mut self, _: &FrameDescriptor) {}
    fn endFrame(&mut self) {}
    fn waitForGPU(&mut self) {}
    unsafe fn wrapCanvasTexture(&mut self, canvas: *mut c_void) -> Option<AnyResourceHandle> {
        assert!(
            self.canvasIdProvider.is_none(),
            "recording canvas requires its typed host owner"
        );
        let real = self
            .real()
            .expect("sessionless recorder needs real context");
        let texture = unsafe { real.borrow_mut().wrapCanvasTexture(canvas) };
        texture
    }
    unsafe fn wrapCanvasTextureInfo(
        &mut self,
        info: CanvasTextureInfo,
    ) -> Option<AnyResourceHandle> {
        let Some(provider) = &mut self.canvasIdProvider else {
            let real = self
                .real()
                .expect("sessionless recorder needs real context");
            return unsafe { real.borrow_mut().wrapCanvasTextureInfo(info) };
        };
        let canvas =
            nux_render_api::canvas_texture_owner(&info).expect("recording canvas host owner");
        let id = provider(canvas);
        let a = self.alloc();
        recordWrapCanvasView(
            &mut self.render.borrow_mut(),
            a.id,
            a.generation,
            id,
            WrapCanvasViewMode::colorView,
        );
        Some(self.makeReservedCanvasView(a.id, a.generation, info.width, info.height))
    }
    fn recordWrapCanvasImage(&mut self, info: CanvasTextureInfo) -> Option<AnyResourceHandle> {
        let Some(provider) = &mut self.canvasIdProvider else {
            let real = self
                .real()
                .expect("sessionless recorder needs real context");
            // The retained canvas owner keeps the projected host fields alive.
            return unsafe { real.borrow_mut().wrapCanvasSampleView(info) };
        };
        // Register the canvas this frame even when no content range opened it.
        let canvas =
            nux_render_api::canvas_texture_owner(&info).expect("recording canvas host owner");
        let id = provider(canvas);
        let a = self.alloc();
        recordWrapCanvasView(
            &mut self.render.borrow_mut(),
            a.id,
            a.generation,
            id,
            WrapCanvasViewMode::sampleView,
        );
        Some(self.makeReservedCanvasView(a.id, a.generation, info.width, info.height))
    }
    fn recordWrapForeignImageView(&mut self, info: CanvasImageInfo) -> Option<AnyResourceHandle> {
        let image = info
            .owner
            .downcast_ref::<Rc<dyn RenderImage>>()
            .expect("recording image host owner");
        let id = self
            .canvasRegistry
            .as_ref()
            .expect("canvas registry")
            .borrow_mut()
            .image_draw_id(image.as_ref());
        let a = self.alloc();
        recordWrapCanvasView(
            &mut self.render.borrow_mut(),
            a.id,
            a.generation,
            id,
            WrapCanvasViewMode::imageView,
        );
        Some(self.makeReservedCanvasView(a.id, a.generation, info.width, info.height))
    }
    fn recordWrapImageView(
        &mut self,
        imageId: u32,
        width: u32,
        height: u32,
    ) -> Option<AnyResourceHandle> {
        let a = self.alloc();
        recordWrapCanvasView(
            &mut self.render.borrow_mut(),
            a.id,
            a.generation,
            imageId,
            WrapCanvasViewMode::imageView,
        );
        Some(self.makeReservedCanvasView(a.id, a.generation, width, height))
    }
    unsafe fn wrapRiveTexture(
        &mut self,
        texture: *mut c_void,
        width: u32,
        height: u32,
    ) -> Option<AnyResourceHandle> {
        eprintln!(
            "rive deferred: TRIPWIRE wrapRiveTexture hit immediately during recording (a script GPU op is not deferred)"
        );
        debug_assert!(false, "wrapRiveTexture must be deferred while recording");
        let real = self.real()?;
        let texture = unsafe { real.borrow_mut().wrapRiveTexture(texture, width, height) };
        texture
    }
    fn shaderTarget(&self) -> ShaderTarget {
        self.caps.shaderTarget
    }
}
