//! Product root for the exact Dawn WebGPU translation.

use std::any::Any;
use std::cell::RefCell;
use std::ffi::CStr;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use super::render_context_webgpu_decl::TextureWebGPUImpl;
use super::render_context_webgpu_decl::{
    ContextOptions, RenderContextWebGPUImpl, RenderTargetWebGPU,
};
use super::webgpu_cpp_decl::{
    Adapter, AdapterInfo, BackendType, Buffer, BufferUsage, CallbackMode, CommandEncoder, Device,
    ErrorType, FeatureName, Instance, InstanceFeatureName, MapAsyncStatus, MapMode,
    PowerPreference, Queue, QueueWorkDoneStatus, RequestAdapterStatus, RequestDeviceStatus,
    Texture, TextureDimension, TextureFormat, TextureUsage, WaitStatus,
};
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use super::webgpu_cpp_decl::{
    CompositeAlphaMode, EmscriptenSurfaceSourceCanvasHTMLSelector, Surface, SurfaceCapabilities,
    SurfaceConfiguration, SurfaceTexture, TextureViewDimension,
};
use super::webgpu_decl::{
    WGPUBufferDescriptor, WGPUExtent3D, WGPUFeatureLevel_Undefined, WGPUFuture, WGPUFutureWaitInfo,
    WGPULimits, WGPUOrigin3D, WGPURequestAdapterOptions, WGPUStringView, WGPUTexelCopyBufferInfo,
    WGPUTexelCopyBufferLayout, WGPUTexelCopyTextureInfo, WGPUTextureAspect_All,
    WGPUTextureDescriptor, WGPU_LIMIT_U32_UNDEFINED, WGPU_STRLEN,
};
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use super::webgpu_decl::{WGPUSurfaceDescriptor, WGPUTextureViewDescriptor};
use crate::exact_gpu_canvas::ExactGpuCanvas;
use crate::exact_source_adapter::ExactSourceBackend;
use crate::mechanical_port::source::include::rive::refcnt_hpp::rcp;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use crate::mechanical_port::source::include::rive::refcnt_hpp::{make_rcp, static_rcp_cast};
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::{
    FlushResources, FrameDescriptor, RenderContext, RenderContextContract,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_impl_hpp::RenderContextImplContract;
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_image_hpp::RiveRenderImageHandle;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use crate::mechanical_port::source::renderer::include::rive::renderer::texture_hpp::Texture as RiveTexture;
use crate::{RenderMode, RendererError};
use nux_render_api::{
    GpuCanvasError, GpuCanvasPipelineShaders, GpuCanvasPlan, GpuCanvasShaderArtifact,
    GpuCanvasShaderProfile, RenderGpuCanvasShader, GUARANTEED_TEXTURE_SIZE,
};

const WAIT_FOREVER: u64 = u64::MAX;
const COPY_ROW_ALIGNMENT: usize = 256;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
const CANVAS_SELECTOR: &[u8; 8] = b"#canvas\0";

fn report_uncaptured_error(_device: &Device, error_type: ErrorType, message: WGPUStringView) {
    eprintln!(
        "exact Dawn WebGPU uncaptured error type={}: {}",
        error_type.0,
        copy_string(&message)
    );
}

pub(crate) struct WebGpuProductBackend {
    instance: Instance,
    adapter: Adapter,
    device: Device,
    queue: Queue,
    context: Option<Pin<Box<RenderContext>>>,
    gpu_canvas: Option<ExactGpuCanvas<super::ContextWGPU>>,
    target: rcp<RenderTargetWebGPU>,
    target_texture: Texture,
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    surface: Surface,
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    surface_format: TextureFormat,
    command_encoder: Option<CommandEncoder>,
    width: u32,
    height: u32,
    frame_number: u64,
    active_frame: bool,
    screen_suspended: bool,
    last_frame_mode: RenderMode,
    target_preserved: bool,
    adapter_name: String,
}

impl WebGpuProductBackend {
    pub(crate) fn new(width: u32, height: u32) -> Result<Self, RendererError> {
        if width == 0 || height == 0 {
            return Err(RendererError::InvalidTextureExtent {
                label: "WebGPU target",
                width,
                height,
                max_dimension: u32::MAX,
            });
        }

        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        let instance = {
            let timed_wait_any = InstanceFeatureName::TimedWaitAny.into();
            let instance_descriptor = super::webgpu_cpp_decl::InstanceDescriptor {
                requiredFeatureCount: 1,
                requiredFeatures: &timed_wait_any,
                ..Default::default()
            };
            unsafe { super::webgpu_cpp_decl::CreateInstance(Some(&instance_descriptor)) }
        };
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        let instance = unsafe { super::webgpu_cpp_decl::CreateInstance(None) };
        if instance.Get().is_null() {
            return Err(RendererError::Adapter(
                "create exact Dawn WebGPU instance".into(),
            ));
        }

        let adapter_result = Rc::new(RefCell::new(None));
        let callback_result = Rc::clone(&adapter_result);
        let adapter_options = WGPURequestAdapterOptions {
            nextInChain: std::ptr::null_mut(),
            featureLevel: WGPUFeatureLevel_Undefined,
            powerPreference: PowerPreference::HighPerformance.into(),
            forceFallbackAdapter: 0,
            backendType: requested_backend().into(),
            compatibleSurface: std::ptr::null_mut(),
        };
        let future = unsafe {
            instance.RequestAdapter(
                &adapter_options,
                callback_mode(),
                move |status, adapter, message| {
                    *callback_result.borrow_mut() = Some((status, adapter, copy_string(&message)));
                },
            )
        };
        await_callback(
            &instance,
            future,
            &adapter_result,
            "request Dawn WebGPU adapter",
        )?;
        let (status, adapter, message) = adapter_result
            .borrow_mut()
            .take()
            .ok_or_else(|| RendererError::Adapter("Dawn adapter callback did not run".into()))?;
        if status != RequestAdapterStatus::Success || adapter.Get().is_null() {
            return Err(RendererError::Adapter(format!(
                "request Dawn WebGPU adapter: {message}"
            )));
        }

        let mut adapter_info = AdapterInfo::default();
        if !unsafe { adapter.GetInfo(&mut adapter_info) }.asBool() {
            return Err(RendererError::Adapter(
                "query Dawn WebGPU adapter information".into(),
            ));
        }
        let expected_backend_type: super::webgpu_decl::WGPUBackendType = expected_backend().into();
        if adapter_info.asRaw().backendType != expected_backend_type {
            return Err(RendererError::Adapter(
                "Dawn selected an unexpected WebGPU backend".into(),
            ));
        }
        let adapter_name = format!(
            "{} {} {} ({})",
            copy_string(&adapter_info.asRaw().vendor),
            copy_string(&adapter_info.asRaw().device),
            copy_string(&adapter_info.asRaw().description),
            backend_name(expected_backend()),
        );
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        if copy_string(&adapter_info.asRaw().device).is_empty() {
            return Err(RendererError::Adapter(
                "Dawn Metal adapter did not report a device name".into(),
            ));
        }

        let clip_distances = FeatureName::ClipDistances.into();
        let supports_clip_distances = unsafe { adapter.HasFeature(clip_distances) }.asBool();
        let mut device_descriptor = super::webgpu_cpp_decl::DeviceDescriptor::default();
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        device_descriptor.SetUncapturedErrorCallback(report_uncaptured_error);
        device_descriptor.requiredFeatureCount = usize::from(supports_clip_distances);
        device_descriptor.requiredFeatures = if supports_clip_distances {
            &clip_distances
        } else {
            std::ptr::null()
        };
        let device_result = Rc::new(RefCell::new(None));
        let callback_result = Rc::clone(&device_result);
        let future = unsafe {
            adapter.RequestDevice(
                &device_descriptor,
                callback_mode(),
                move |status, device, message| {
                    *callback_result.borrow_mut() = Some((status, device, copy_string(&message)));
                },
            )
        };
        await_callback(
            &instance,
            future,
            &device_result,
            "request Dawn WebGPU device",
        )?;
        let (status, device, message) = device_result
            .borrow_mut()
            .take()
            .ok_or_else(|| RendererError::Device("Dawn device callback did not run".into()))?;
        if status != RequestDeviceStatus::Success || device.Get().is_null() {
            return Err(RendererError::Device(format!(
                "request exact Dawn WebGPU device: {message}"
            )));
        }
        let queue = unsafe { device.GetQueue() };
        if queue.Get().is_null() {
            return Err(RendererError::Device(
                "obtain exact Dawn WebGPU queue".into(),
            ));
        }

        let mut context = super::render_context_webgpu_decl::MakeContext(
            adapter.clone(),
            device.clone(),
            queue.clone(),
            ContextOptions::default(),
        );
        #[cfg(feature = "rive-decoders")]
        crate::exact_source_adapter::install_bitmap_decoder(context.as_mut());
        let implementation = unsafe {
            &mut *Pin::get_unchecked_mut(context.as_mut())
                .static_impl_cast::<RenderContextWebGPUImpl>()
        };

        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        let (target, target_texture) = {
            let texture_descriptor = WGPUTextureDescriptor {
                usage: (TextureUsage::RenderAttachment
                    | TextureUsage::CopySrc
                    | TextureUsage::TextureBinding)
                    .intoBitmask()
                    .into(),
                dimension: TextureDimension::e2D.into(),
                size: WGPUExtent3D {
                    width,
                    height,
                    depthOrArrayLayers: 1,
                },
                format: TextureFormat::RGBA8Unorm.into(),
                ..Default::default()
            };
            let target_texture = unsafe { device.CreateTexture(&texture_descriptor) };
            if target_texture.Get().is_null() {
                return Err(RendererError::Device(
                    "create exact Dawn WebGPU target texture".into(),
                ));
            }
            let mut target =
                implementation.makeRenderTarget(TextureFormat::RGBA8Unorm, width, height);
            if !target.operator_bool() {
                return Err(RendererError::Device(
                    "create exact Dawn WebGPU render target".into(),
                ));
            }
            let target_view = unsafe { target_texture.CreateView(std::ptr::null()) };
            if target_view.Get().is_null() {
                return Err(RendererError::Device(
                    "create exact Dawn WebGPU target view".into(),
                ));
            }
            unsafe { &mut *target.get() }.setTargetTextureView(target_view, target_texture.clone());
            (target, target_texture)
        };

        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        let (target, target_texture, surface, surface_format) = {
            let selector = CANVAS_SELECTOR.as_ptr().cast::<std::ffi::c_char>();
            let mut html_selector = EmscriptenSurfaceSourceCanvasHTMLSelector::default();
            html_selector.selector = WGPUStringView {
                data: selector,
                length: CANVAS_SELECTOR.len() - 1,
            };
            let surface_descriptor = WGPUSurfaceDescriptor {
                nextInChain: (&mut html_selector.chain) as *mut _,
                ..Default::default()
            };
            let surface = unsafe { instance.CreateSurface(&surface_descriptor) };
            if surface.Get().is_null() {
                return Err(RendererError::Device(
                    "create exact wasm32 WebGPU canvas surface".into(),
                ));
            }

            let mut capabilities = SurfaceCapabilities::default();
            if !unsafe { surface.GetCapabilities(adapter.Get(), &mut capabilities) }.asBool()
                || capabilities.asRaw().formatCount == 0
                || capabilities.asRaw().formats.is_null()
            {
                return Err(RendererError::Device(
                    "query exact wasm32 WebGPU surface capabilities".into(),
                ));
            }
            let advertised = unsafe { *capabilities.asRaw().formats };
            let surface_format = if advertised == TextureFormat::RGBA8Unorm.into()
                || advertised == TextureFormat::BGRA8Unorm.into()
            {
                TextureFormat::from(advertised)
            } else {
                TextureFormat::RGBA8Unorm
            };
            let surface_configuration =
                browser_surface_configuration(&device, surface_format, width, height);
            unsafe { surface.Configure(&surface_configuration) };
            (rcp::new(), Texture::default(), surface, surface_format)
        };

        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            context: Some(context),
            gpu_canvas: None,
            target,
            target_texture,
            #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
            surface,
            #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
            surface_format,
            command_encoder: None,
            width,
            height,
            frame_number: 0,
            active_frame: false,
            screen_suspended: false,
            last_frame_mode: RenderMode::RasterOrdering,
            target_preserved: false,
            adapter_name,
        })
    }

    /// A backend that is nothing but a device, for the fake device's tests. It
    /// has no context and must not be dropped, since that destroys the device.
    #[cfg(all(test, feature = "renderer-webgpu", not(target_family = "wasm")))]
    pub(crate) fn with_null_device_for_test() -> Self {
        Self {
            instance: Instance::default(),
            adapter: Adapter::default(),
            device: Device::default(),
            queue: Queue::default(),
            context: None,
            gpu_canvas: None,
            target: rcp::new(),
            target_texture: Texture::default(),
            command_encoder: None,
            width: 1,
            height: 1,
            frame_number: 0,
            active_frame: false,
            screen_suspended: false,
            last_frame_mode: RenderMode::RasterOrdering,
            target_preserved: false,
            adapter_name: String::new(),
        }
    }

    pub(crate) fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    /// The device's own limit on a texture's side. Upstream's WebGPU never writes
    /// `maxTextureSize`, which caps images and the feather atlas at 2,048, so this
    /// is a read of its own for what only the device limits.
    pub(crate) fn device_max_texture_size(&self) -> u32 {
        let mut limits = WGPULimits::default();
        let limits_valid = unsafe { self.device.GetLimits(&mut limits) }.asBool();
        let dimension = limits.maxTextureDimension2D;
        if limits_valid && dimension != 0 && dimension != WGPU_LIMIT_U32_UNDEFINED {
            dimension
        } else {
            GUARANTEED_TEXTURE_SIZE
        }
    }

    fn context_pin(&mut self) -> Pin<&mut RenderContext> {
        self.context.as_mut().expect("live WebGPU context").as_mut()
    }

    fn implementation_mut(&mut self) -> &mut RenderContextWebGPUImpl {
        unsafe {
            &mut *Pin::get_unchecked_mut(self.context_pin())
                .static_impl_cast::<RenderContextWebGPUImpl>()
        }
    }

    fn gpu_canvas_mut(
        &mut self,
    ) -> Result<&mut ExactGpuCanvas<super::ContextWGPU>, GpuCanvasError> {
        if self.gpu_canvas.is_none() {
            let context = unsafe { Pin::get_unchecked_mut(self.context_pin()) }.oreExecutable();
            let context = match unsafe { context.as_ref() } {
                Some(
                    crate::mechanical_port::source::include::rive::factory_hpp::OreContext::WGPU(
                        context,
                    ),
                ) => context.clone(),
                _ => {
                    return Err(GpuCanvasError::new(
                        "exact WebGPU ORE context is unavailable",
                    ));
                }
            };
            self.gpu_canvas = Some(ExactGpuCanvas::new_shared(
                context,
                GpuCanvasShaderProfile::WebGpu,
            )?);
        }
        Ok(self
            .gpu_canvas
            .as_mut()
            .expect("initialized WebGPU ORE context"))
    }

    fn resize_target(&mut self, width: u32, height: u32) -> Result<(), RendererError> {
        if width == 0 || height == 0 {
            return Err(RendererError::InvalidTextureExtent {
                label: "WebGPU target",
                width,
                height,
                max_dimension: u32::MAX,
            });
        }
        if self.active_frame {
            return Err(RendererError::Device(
                "cannot resize exact WebGPU target while a frame is active".into(),
            ));
        }
        if (width, height) == (self.width, self.height) {
            return Ok(());
        }

        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        {
            self.target.operator_assign_null();
            let configuration =
                browser_surface_configuration(&self.device, self.surface_format, width, height);
            unsafe { self.surface.Configure(&configuration) };
            self.width = width;
            self.height = height;
            Ok(())
        }

        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        Err(RendererError::Device(
            "native exact WebGPU target resize is not exposed".into(),
        ))
    }

    fn submit_and_wait(
        &self,
        command_buffer: &super::webgpu_cpp_decl::CommandBuffer,
    ) -> Result<(), RendererError> {
        let raw = command_buffer.Get();
        unsafe { self.queue.Submit(1, &raw) };
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        return Ok(());

        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        {
            let completion = Rc::new(RefCell::new(None));
            let callback_completion = Rc::clone(&completion);
            let future = unsafe {
                self.queue
                    .OnSubmittedWorkDone(CallbackMode::WaitAnyOnly, move |status, message| {
                        *callback_completion.borrow_mut() = Some((status, copy_string(&message)));
                    })
            };
            await_future(&self.instance, future, "wait for Dawn queue")?;
            let (status, message) = completion
                .borrow_mut()
                .take()
                .ok_or_else(|| RendererError::Device("Dawn queue callback did not run".into()))?;
            if status != QueueWorkDoneStatus::Success {
                return Err(RendererError::Device(format!(
                    "Dawn queue completion failed: {message}"
                )));
            }
            Ok(())
        }
    }

    fn read_pixels(&self) -> Result<Vec<u8>, RendererError> {
        let packed_row_bytes = usize::try_from(u64::from(self.width) * 4)
            .map_err(|_| RendererError::Map("WebGPU row size overflow".into()))?;
        let padded_row_bytes = packed_row_bytes
            .checked_add(COPY_ROW_ALIGNMENT - 1)
            .map(|value| value & !(COPY_ROW_ALIGNMENT - 1))
            .ok_or_else(|| RendererError::Map("WebGPU padded row size overflow".into()))?;
        let readback_size = padded_row_bytes
            .checked_mul(self.height as usize)
            .ok_or_else(|| RendererError::Map("WebGPU readback size overflow".into()))?;
        let buffer_descriptor = WGPUBufferDescriptor {
            usage: (BufferUsage::CopyDst | BufferUsage::MapRead)
                .intoBitmask()
                .into(),
            size: readback_size as u64,
            ..Default::default()
        };
        let readback = unsafe { self.device.CreateBuffer(&buffer_descriptor) };
        let encoder = unsafe { self.device.CreateCommandEncoder(std::ptr::null()) };
        if readback.Get().is_null() || encoder.Get().is_null() {
            return Err(RendererError::Map(
                "create exact Dawn WebGPU readback resources".into(),
            ));
        }
        let source = WGPUTexelCopyTextureInfo {
            texture: self.target_texture.Get(),
            mipLevel: 0,
            origin: WGPUOrigin3D { x: 0, y: 0, z: 0 },
            aspect: WGPUTextureAspect_All,
        };
        let destination = WGPUTexelCopyBufferInfo {
            layout: WGPUTexelCopyBufferLayout {
                offset: 0,
                bytesPerRow: padded_row_bytes as u32,
                rowsPerImage: self.height,
            },
            buffer: readback.Get(),
        };
        let extent = WGPUExtent3D {
            width: self.width,
            height: self.height,
            depthOrArrayLayers: 1,
        };
        unsafe { encoder.CopyTextureToBuffer(&source, &destination, &extent) };
        let command_buffer = unsafe { encoder.Finish(std::ptr::null()) };
        if command_buffer.Get().is_null() {
            return Err(RendererError::Map(
                "finish exact Dawn WebGPU readback commands".into(),
            ));
        }
        let raw = command_buffer.Get();
        unsafe { self.queue.Submit(1, &raw) };

        let mapping = Rc::new(RefCell::new(None));
        let callback_mapping = Rc::clone(&mapping);
        let future = unsafe {
            readback.MapAsync(
                MapMode::Read.into(),
                0,
                readback_size,
                callback_mode(),
                move |status, message| {
                    *callback_mapping.borrow_mut() = Some((status, copy_string(&message)));
                },
            )
        };
        await_callback(&self.instance, future, &mapping, "map Dawn readback buffer")?;
        let (status, message) = mapping
            .borrow_mut()
            .take()
            .ok_or_else(|| RendererError::Map("Dawn map callback did not run".into()))?;
        if status != MapAsyncStatus::Success {
            return Err(RendererError::Map(format!(
                "Dawn readback mapping failed: {message}"
            )));
        }
        let mapped = unsafe { readback.GetConstMappedRange(0, readback_size) }.cast::<u8>();
        if mapped.is_null() {
            unsafe { readback.Unmap() };
            return Err(RendererError::Map(
                "Dawn readback returned a null mapped range".into(),
            ));
        }
        let source = unsafe { std::slice::from_raw_parts(mapped, readback_size) };
        let mut pixels = vec![0; packed_row_bytes * self.height as usize];
        for row in 0..self.height as usize {
            let source_row = row;
            let source_pixels = &source[source_row * padded_row_bytes..][..packed_row_bytes];
            let destination = &mut pixels[row * packed_row_bytes..][..packed_row_bytes];
            destination.copy_from_slice(source_pixels);
        }
        unsafe { readback.Unmap() };
        Ok(pixels)
    }
}

impl ExactSourceBackend for WebGpuProductBackend {
    fn ore_target_desc(&self) -> nux_ore_metal::context::TargetDesc {
        let target = unsafe { &*self.target.get() };
        match target.framebufferFormat() {
            TextureFormat::RGBA8Unorm => {
                nux_ore_metal::context::TargetDesc::color8(self.width, self.height, false)
            }
            TextureFormat::BGRA8Unorm => {
                nux_ore_metal::context::TargetDesc::color8(self.width, self.height, true)
            }
            _ => Default::default(),
        }
    }

    fn ore_render_target(&mut self) -> Option<nux_ore_metal::context::RenderTargetInfo> {
        if self.ore_target_desc().width == 0 {
            return None;
        }
        Some(nux_ore_metal::context::RenderTargetInfo {
            target: self.target.get().cast(),
            width: self.width,
            height: self.height,
            owner: Some(Rc::new(self.target.clone())),
        })
    }

    fn set_target_preserved(&mut self, preserved: bool) {
        self.target_preserved = preserved;
        if self.active_frame {
            unsafe { Pin::get_unchecked_mut(self.context_pin()) }
                .m_frame_descriptor
                .loadAction = if preserved {
                crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::LoadAction::preserveRenderTarget
            } else {
                crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::LoadAction::clear
            };
        }
    }
    fn context_mut(&mut self) -> Pin<&mut RenderContext> {
        self.context_pin()
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), RendererError> {
        self.resize_target(width, height)
    }

    fn begin_frame(&mut self, clear_color: u32, mode: RenderMode) -> Result<u64, RendererError> {
        if self.active_frame {
            return Err(RendererError::Device(
                "exact WebGPU context already has an active frame".into(),
            ));
        }
        self.gpu_canvas_mut()
            .map_err(|error| RendererError::Device(error.to_string()))?;
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        {
            let mut surface_texture = SurfaceTexture::default();
            unsafe { self.surface.GetCurrentTexture(&mut surface_texture) };
            if surface_texture.texture.Get().is_null() {
                return Err(RendererError::Device(
                    "acquire exact wasm32 WebGPU canvas texture".into(),
                ));
            }
            let surface_width = unsafe { surface_texture.texture.GetWidth() };
            let surface_height = unsafe { surface_texture.texture.GetHeight() };
            if !self.target.operator_bool() {
                let mut target = self.context_pin();
                let implementation = unsafe {
                    &mut *Pin::get_unchecked_mut(target.as_mut())
                        .static_impl_cast::<RenderContextWebGPUImpl>()
                };
                self.target = implementation.makeRenderTarget(
                    self.surface_format,
                    surface_width,
                    surface_height,
                );
                if !self.target.operator_bool() {
                    return Err(RendererError::Device(
                        "create exact wasm32 WebGPU render target".into(),
                    ));
                }
            }
            debug_assert_eq!(unsafe { &*self.target.get() }.width(), surface_width);
            debug_assert_eq!(unsafe { &*self.target.get() }.height(), surface_height);
            let view_descriptor = WGPUTextureViewDescriptor {
                format: self.surface_format.into(),
                dimension: TextureViewDimension::e2D.into(),
                ..Default::default()
            };
            let target_view = unsafe { surface_texture.texture.CreateView(&view_descriptor) };
            if target_view.Get().is_null() {
                return Err(RendererError::Device(
                    "create exact wasm32 WebGPU canvas texture view".into(),
                ));
            }
            unsafe { &mut *self.target.get() }
                .setTargetTextureView(target_view, surface_texture.texture.clone());
            self.target_texture = surface_texture.texture;
        }
        let encoder = unsafe { self.device.CreateCommandEncoder(std::ptr::null()) };
        if encoder.Get().is_null() {
            return Err(RendererError::Device(
                "create exact Dawn WebGPU command encoder".into(),
            ));
        }
        let mut descriptor = FrameDescriptor {
            renderTargetWidth: self.width,
            renderTargetHeight: self.height,
            clearColor: clear_color,
            loadAction: if self.target_preserved {
                crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::LoadAction::preserveRenderTarget
            } else {
                crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::LoadAction::clear
            },
            ..FrameDescriptor::default()
        };
        match mode {
            RenderMode::RasterOrdering => {}
            RenderMode::Msaa => descriptor.msaaSampleCount = 4,
            RenderMode::ClockwiseMsaa1 => {
                descriptor.msaaSampleCount = 1;
                descriptor.clockwiseFillOverride = true;
            }
            RenderMode::ClockwiseAtomic => {
                descriptor.disableRasterOrdering = true;
                descriptor.clockwiseFillOverride = true;
            }
            RenderMode::ClockwiseInkbleed => {
                descriptor.msaaSampleCount = 1;
                descriptor.clockwiseFillOverride = true;
                descriptor.inkbleedOverride = true;
            }
        }
        unsafe { Pin::get_unchecked_mut(self.context_pin()) }.beginFrameExecutable(&descriptor);
        self.frame_number = self.frame_number.wrapping_add(1);
        // TestingWindow::beginOreFrame retains a copy of the encoder shared
        // with ORE; the product frame submits it after both ORE and 2D work.
        self.gpu_canvas
            .as_mut()
            .expect("initialized ORE context")
            .context_mut()
            .beginFrameExternal(encoder.clone());
        self.command_encoder = Some(encoder);
        self.active_frame = true;
        self.screen_suspended = false;
        self.last_frame_mode = mode;
        Ok(self.frame_number)
    }

    fn suspend_screen_frame(&mut self) -> Result<bool, RendererError> {
        if !self.active_frame || self.screen_suspended {
            return Ok(false);
        }
        self.gpu_canvas
            .as_mut()
            .expect("active ORE frame")
            .end_frame();
        let encoder = self
            .command_encoder
            .as_ref()
            .ok_or_else(|| RendererError::Device("missing WebGPU command encoder".into()))?;
        let resources = FlushResources {
            renderTarget: self.target.get().cast(),
            externalCommandBuffer: encoder.Get().cast(),
            currentFrameNumber: self.frame_number,
            safeFrameNumber: self.frame_number.saturating_sub(1),
        };
        unsafe {
            Pin::get_unchecked_mut(self.context_pin()).flushExecutable(&resources);
        }
        let encoder = self.command_encoder.take().expect("live WebGPU encoder");
        let command_buffer = unsafe { encoder.Finish(std::ptr::null()) };
        if command_buffer.Get().is_null() {
            self.active_frame = false;
            self.screen_suspended = false;
            return Err(RendererError::Device(
                "finish suspended WebGPU screen pass".into(),
            ));
        }
        if let Err(error) = self.submit_and_wait(&command_buffer) {
            self.active_frame = false;
            self.screen_suspended = false;
            #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
            {
                self.target_texture = Texture::default();
            }
            return Err(error);
        }
        self.screen_suspended = true;
        Ok(true)
    }

    fn resume_screen_frame(&mut self) -> Result<(), RendererError> {
        if !self.active_frame || !self.screen_suspended {
            return Ok(());
        }
        let encoder = unsafe { self.device.CreateCommandEncoder(std::ptr::null()) };
        if encoder.Get().is_null() {
            return Err(RendererError::Device(
                "create WebGPU command encoder for resumed screen pass".into(),
            ));
        }
        let mut descriptor = FrameDescriptor {
            renderTargetWidth: self.width,
            renderTargetHeight: self.height,
            clearColor: 0,
            loadAction: crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::LoadAction::preserveRenderTarget,
            ..FrameDescriptor::default()
        };
        match self.last_frame_mode {
            RenderMode::RasterOrdering => {}
            RenderMode::Msaa => descriptor.msaaSampleCount = 4,
            RenderMode::ClockwiseMsaa1 => {
                descriptor.msaaSampleCount = 1;
                descriptor.clockwiseFillOverride = true;
            }
            RenderMode::ClockwiseAtomic => {
                descriptor.disableRasterOrdering = true;
                descriptor.clockwiseFillOverride = true;
            }
            RenderMode::ClockwiseInkbleed => {
                descriptor.msaaSampleCount = 1;
                descriptor.clockwiseFillOverride = true;
                descriptor.inkbleedOverride = true;
            }
        }
        unsafe { Pin::get_unchecked_mut(self.context_pin()) }.beginFrameExecutable(&descriptor);
        self.gpu_canvas
            .as_mut()
            .expect("initialized ORE context")
            .context_mut()
            .beginFrameExternal(encoder.clone());
        self.command_encoder = Some(encoder);
        self.screen_suspended = false;
        Ok(())
    }

    fn finish_frame(&mut self, frame_number: u64) -> Result<Vec<u8>, RendererError> {
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        {
            let _ = frame_number;
            return Err(RendererError::Map(
                "browser WebGPU readback is asynchronous; use finish_present".into(),
            ));
        }

        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        {
            self.finish_commands(frame_number)?;
            self.read_pixels()
        }
    }

    fn finish_frame_without_readback(&mut self, frame_number: u64) -> Result<(), RendererError> {
        self.finish_commands(frame_number)
    }

    fn abort_frame(&mut self) {
        if self.active_frame {
            if !self.screen_suspended {
                self.gpu_canvas
                    .as_mut()
                    .expect("active ORE frame")
                    .end_frame();
                unsafe { Pin::get_unchecked_mut(self.context_pin()) }.abortFrameExecutable();
                self.command_encoder.take();
            }
            self.active_frame = false;
            self.screen_suspended = false;
            #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
            {
                self.target_texture = Texture::default();
            }
        }
    }

    fn gpu_canvas_shader_profile(&self) -> GpuCanvasShaderProfile {
        GpuCanvasShaderProfile::WebGpu
    }

    fn make_gpu_canvas_shader_artifact(
        &mut self,
        artifact: &GpuCanvasShaderArtifact,
        execution_anchor: Rc<dyn Any>,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.gpu_canvas_mut()?
            .make_shader_artifact(artifact, execution_anchor)
    }

    fn make_gpu_canvas_shader_occurrence(
        &mut self,
        prepared: &Arc<dyn RenderGpuCanvasShader>,
        execution_anchor: Rc<dyn Any>,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.gpu_canvas_mut()?
            .make_shader_occurrence(prepared, execution_anchor)
    }

    fn make_gpu_canvas_image_with_pipelines(
        &mut self,
        pipelines: &[GpuCanvasPipelineShaders],
        plan: &GpuCanvasPlan,
        execution_anchor: Rc<dyn Any>,
    ) -> Result<RiveRenderImageHandle, GpuCanvasError> {
        // Scripted drawables materialize their offscreen image while the outer
        // presentation frame is being recorded. WebGPU permits a second
        // encoder to submit at that point: queue order makes the completed
        // offscreen write visible before the still-unsubmitted presentation
        // commands sample it. The two ORE contexts never share an encoder.
        let canvas = self
            .implementation_mut()
            .makeRenderCanvas(plan.width, plan.height);
        if !canvas.operator_bool() {
            return Err(GpuCanvasError::new(
                "exact WebGPU failed to create a GPU-canvas render target",
            ));
        }
        if self.active_frame && !self.screen_suspended {
            return self.gpu_canvas_mut()?.execute_current_frame(
                &canvas,
                pipelines,
                plan,
                &execution_anchor,
            );
        }
        let encoder = unsafe { self.device.CreateCommandEncoder(std::ptr::null()) };
        if encoder.Get().is_null() {
            return Err(GpuCanvasError::new(
                "exact WebGPU failed to create a GPU-canvas command encoder",
            ));
        }
        let execution = {
            let gpu_canvas = self.gpu_canvas_mut()?;
            let frame_number = gpu_canvas.next_frame_number();
            gpu_canvas.context_mut().beginFrameExternal(encoder.clone());
            let result =
                gpu_canvas.execute_current_frame(&canvas, pipelines, plan, &execution_anchor);
            gpu_canvas.end_frame();
            let _ = frame_number;
            result
        };
        let command_buffer = unsafe { encoder.Finish(std::ptr::null()) };
        if command_buffer.Get().is_null() {
            return Err(GpuCanvasError::new(
                "exact WebGPU failed to finish GPU-canvas commands",
            ));
        }
        self.submit_and_wait(&command_buffer)
            .map_err(|error| GpuCanvasError::new(error.to_string()))?;
        execution
    }
}

impl WebGpuProductBackend {
    fn finish_commands(&mut self, frame_number: u64) -> Result<(), RendererError> {
        if !self.active_frame || frame_number != self.frame_number {
            return Err(RendererError::Device(
                "exact WebGPU frame ownership mismatch".into(),
            ));
        }
        if self.screen_suspended {
            self.active_frame = false;
            self.screen_suspended = false;
            #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
            {
                self.target_texture = Texture::default();
            }
            return Ok(());
        }
        self.gpu_canvas
            .as_mut()
            .expect("active ORE frame")
            .end_frame();
        let encoder = self
            .command_encoder
            .as_ref()
            .ok_or_else(|| RendererError::Device("missing WebGPU command encoder".into()))?;
        let resources = FlushResources {
            renderTarget: self.target.get().cast(),
            externalCommandBuffer: encoder.Get().cast(),
            currentFrameNumber: frame_number,
            safeFrameNumber: frame_number.saturating_sub(1),
        };
        unsafe {
            Pin::get_unchecked_mut(self.context_pin()).flushExecutable(&resources);
        }
        let encoder = self.command_encoder.take().expect("live WebGPU encoder");
        let command_buffer = unsafe { encoder.Finish(std::ptr::null()) };
        if command_buffer.Get().is_null() {
            self.active_frame = false;
            return Err(RendererError::Device(
                "finish exact Dawn WebGPU commands".into(),
            ));
        }
        let completion = self.submit_and_wait(&command_buffer);
        self.active_frame = false;
        completion?;
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        {
            self.target_texture = Texture::default();
        }
        Ok(())
    }
}

impl Drop for WebGpuProductBackend {
    fn drop(&mut self) {
        self.abort_frame();
        self.gpu_canvas.take();
        self.target.operator_assign_null();
        self.context.take();
        self.command_encoder.take();
        unsafe { self.device.Destroy() };
        let _ = (&self.adapter, &self.queue);
    }
}

// Browser image sources (a canvas or a video frame, for example) have no webgpu.h
// representation. The WebGPU host (tools/webgpu-renderer-replay/webgpu-host.js)
// lends one to the ABI for a single copy: importExternalImage returns the
// handle its copy import reads, and releaseExternalImage takes it back and
// says why the copy failed, if it did.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod external_image_host {
    use super::super::webgpu_decl::{WGPUBool, WGPUQueue, WGPUTexture};
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(catch, js_namespace = __nuxieWebGpuPlatform, js_name = importExternalImage)]
        pub(super) fn import_external_image(source: &JsValue) -> Result<u32, JsValue>;
        #[wasm_bindgen(catch, js_namespace = __nuxieWebGpuPlatform, js_name = releaseExternalImage)]
        pub(super) fn release_external_image(image: u32) -> Result<Option<String>, JsValue>;
    }

    unsafe extern "C" {
        /// `GPUQueue.copyExternalImageToTexture` into mip 0 of `destination`,
        /// converting to sRGB and premultiplying alpha. Returns 1 on success.
        pub(super) fn nuxieWgpuQueueCopyExternalImageToTexture(
            queue: WGPUQueue,
            image: u32,
            destination: WGPUTexture,
            width: u32,
            height: u32,
        ) -> WGPUBool;
    }
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
impl WebGpuProductBackend {
    /// A texture `copyExternalImageToTexture` can write and the image paint
    /// samples: the single-level RGBA8 texture `makeImageTexture` gives decoded
    /// images, plus the render-attachment usage the external copy requires.
    pub(crate) fn make_external_image_texture(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<rcp<RiveTexture>, RendererError> {
        let descriptor = WGPUTextureDescriptor {
            usage: (TextureUsage::TextureBinding
                | TextureUsage::CopyDst
                | TextureUsage::RenderAttachment)
                .intoBitmask()
                .into(),
            dimension: TextureDimension::e2D.into(),
            size: WGPUExtent3D {
                width,
                height,
                depthOrArrayLayers: 1,
            },
            format: TextureFormat::RGBA8Unorm.into(),
            ..Default::default()
        };
        let texture = unsafe { self.device.CreateTexture(&descriptor) };
        if texture.Get().is_null() {
            return Err(RendererError::Device(
                "create WebGPU external image texture".into(),
            ));
        }
        let texture = make_rcp(|| *TextureWebGPUImpl::new(width, height, texture));
        Ok(unsafe { static_rcp_cast(texture) })
    }

    /// Copy `source` into the texture behind `image` on the queue, stored as
    /// decoded images are: sRGB with premultiplied alpha. Queue order keeps
    /// the copy after every submitted draw that sampled the old contents.
    pub(crate) fn copy_external_image(
        &mut self,
        source: &wasm_bindgen::JsValue,
        image: &RiveRenderImageHandle,
        width: u32,
        height: u32,
    ) -> Result<(), RendererError> {
        let texture = image.source().refTexture();
        if texture.get().is_null() {
            return Err(RendererError::InvalidImageUpload(
                "external image target has no texture".into(),
            ));
        }
        let destination = unsafe { (*texture.get()).nativeHandle() }.cast();
        let lent = external_image_host::import_external_image(source).map_err(|error| {
            RendererError::InvalidImageUpload(format!("lend external image to WebGPU: {error:?}"))
        })?;
        let copied = unsafe {
            external_image_host::nuxieWgpuQueueCopyExternalImageToTexture(
                self.queue.Get(),
                lent,
                destination,
                width,
                height,
            )
        };
        let failure = external_image_host::release_external_image(lent)
            .ok()
            .flatten();
        if copied == 0 {
            return Err(RendererError::InvalidImageUpload(format!(
                "WebGPU rejected the external image copy: {}",
                failure.as_deref().unwrap_or("no reason given")
            )));
        }
        Ok(())
    }
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn browser_surface_configuration(
    device: &Device,
    format: TextureFormat,
    width: u32,
    height: u32,
) -> SurfaceConfiguration {
    SurfaceConfiguration {
        device: device.clone(),
        format: format.into(),
        usage: (TextureUsage::RenderAttachment
            | TextureUsage::CopySrc
            | TextureUsage::CopyDst
            | TextureUsage::TextureBinding)
            .intoBitmask()
            .into(),
        width,
        height,
        alphaMode: CompositeAlphaMode::Opaque.into(),
        ..Default::default()
    }
}

fn await_future(
    instance: &Instance,
    future: WGPUFuture,
    operation: &'static str,
) -> Result<(), RendererError> {
    let mut wait = WGPUFutureWaitInfo {
        future,
        completed: 0,
    };
    let status = unsafe { instance.WaitAny(1, &mut wait, WAIT_FOREVER) };
    if status != WaitStatus::Success {
        return Err(RendererError::Device(format!(
            "{operation}: WaitAny returned {status:?}"
        )));
    }
    Ok(())
}

fn callback_mode() -> CallbackMode {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    return CallbackMode::AllowSpontaneous;
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    return CallbackMode::WaitAnyOnly;
}

fn requested_backend() -> BackendType {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    return BackendType::Undefined;
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    return BackendType::Metal;
}

fn expected_backend() -> BackendType {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    return BackendType::WebGPU;
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    return BackendType::Metal;
}

fn backend_name(backend: BackendType) -> &'static str {
    if backend == BackendType::Undefined {
        "<unknown backend>"
    } else if backend == BackendType::Null {
        "<null backend>"
    } else if backend == BackendType::WebGPU {
        "WebGPU"
    } else if backend == BackendType::D3D11 {
        "D3D11"
    } else if backend == BackendType::D3D12 {
        "D3D12"
    } else if backend == BackendType::Metal {
        "Metal"
    } else if backend == BackendType::Vulkan {
        "Vulkan"
    } else if backend == BackendType::OpenGL {
        "OpenGL"
    } else if backend == BackendType::OpenGLES {
        "OpenGLES"
    } else {
        "<unknown backend>"
    }
}

fn await_callback<T>(
    instance: &Instance,
    future: WGPUFuture,
    result: &Rc<RefCell<Option<T>>>,
    operation: &'static str,
) -> Result<(), RendererError> {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        let _ = (instance, future);
        if result.borrow().is_none() {
            return Err(RendererError::Device(format!(
                "{operation}: wasm32 host callback was not delivered synchronously"
            )));
        }
        Ok(())
    }
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        let _ = result;
        await_future(instance, future, operation)
    }
}

fn copy_string(value: &WGPUStringView) -> String {
    if value.data.is_null() {
        return String::new();
    }
    let length = if value.length == WGPU_STRLEN {
        unsafe { CStr::from_ptr(value.data) }.to_bytes().len()
    } else {
        value.length
    };
    let bytes = unsafe { std::slice::from_raw_parts(value.data.cast::<u8>(), length) };
    String::from_utf8_lossy(bytes).into_owned()
}
