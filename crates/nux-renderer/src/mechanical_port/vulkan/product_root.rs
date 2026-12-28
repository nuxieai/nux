//! Headless native product root for the exact Vulkan translation.

#[cfg(test)]
#[path = "vulkan_bootstrap_enumeration_test.rs"]
mod vulkan_bootstrap_enumeration_test;

#[cfg(feature = "native-ore-vulkan-experimental")]
use std::any::Any;
use std::ffi::{CStr, CString, c_void};
#[cfg(target_os = "macos")]
use std::path::PathBuf;
use std::pin::Pin;
use std::ptr::NonNull;
#[cfg(feature = "native-ore-vulkan-experimental")]
use std::rc::Rc;
#[cfg(feature = "native-ore-vulkan-experimental")]
use std::sync::Arc;

use ash::vk;
use ash::vk::Handle;

#[cfg(target_os = "android")]
use super::hardware_buffer::{HardwareBufferConverter, VideoColor};
use super::render_context_vulkan_decl::{ContextOptions, RenderContextVulkanImpl};
use super::render_target_vulkan_decl::{RenderTargetVulkanApi, RenderTargetVulkanImpl};
use super::vkutil_decl::{ImageAccess, ImageAccessAction};
use super::vulkan_context_decl::VulkanFeatures;
#[cfg(feature = "native-ore-vulkan-experimental")]
use crate::exact_gpu_canvas::ExactGpuCanvas;
use crate::exact_source_adapter::ExactSourceBackend;
use crate::mechanical_port::source::include::rive::refcnt_hpp::rcp;
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::{
    FlushResources, FrameDescriptor, OreContext, RenderContext, RenderContextContract,
};
#[cfg(feature = "native-ore-vulkan-experimental")]
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_image_hpp::RiveRenderImageHandle;
#[cfg(target_os = "android")]
use crate::video_frame_geometry::FrameRegion;
use crate::{RenderMode, RendererError};
#[cfg(feature = "native-ore-vulkan-experimental")]
use nux_render_api::{
    GpuCanvasError, GpuCanvasPipelineShaders, GpuCanvasPlan, GpuCanvasShaderArtifact,
    GpuCanvasShaderProfile, RenderGpuCanvasShader,
};

const TARGET_FORMAT: vk::Format = vk::Format::B8G8R8A8_UNORM;
const TARGET_USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw()
        | vk::ImageUsageFlags::INPUT_ATTACHMENT.as_raw()
        | vk::ImageUsageFlags::TRANSFER_SRC.as_raw()
        | vk::ImageUsageFlags::TRANSFER_DST.as_raw(),
);

struct TargetResources {
    image: vk::Image,
    image_memory: vk::DeviceMemory,
    image_view: vk::ImageView,
    readback: vk::Buffer,
    readback_memory: vk::DeviceMemory,
    command_pool: vk::CommandPool,
    command_buffer: vk::CommandBuffer,
    fence: vk::Fence,
}

impl TargetResources {
    fn empty() -> Self {
        Self {
            image: vk::Image::null(),
            image_memory: vk::DeviceMemory::null(),
            image_view: vk::ImageView::null(),
            readback: vk::Buffer::null(),
            readback_memory: vk::DeviceMemory::null(),
            command_pool: vk::CommandPool::null(),
            command_buffer: vk::CommandBuffer::null(),
            fence: vk::Fence::null(),
        }
    }
}

struct TargetResourcesGuard<'a> {
    device: &'a ash::Device,
    resources: TargetResources,
    armed: bool,
}

impl<'a> TargetResourcesGuard<'a> {
    fn new(device: &'a ash::Device) -> Self {
        Self {
            device,
            resources: TargetResources::empty(),
            armed: true,
        }
    }

    fn finish(mut self) -> TargetResources {
        let resources = std::mem::replace(&mut self.resources, TargetResources::empty());
        self.armed = false;
        resources
    }
}

impl Drop for TargetResourcesGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            unsafe { destroy_target_resources(self.device, &self.resources) };
        }
    }
}

pub(crate) struct VulkanProductBackend {
    entry: ash::Entry,
    instance: ash::Instance,
    physical_device: vk::PhysicalDevice,
    device: ash::Device,
    queue: vk::Queue,
    queue_family_index: u32,
    context: Option<Pin<Box<RenderContext>>>,
    #[cfg(feature = "native-ore-vulkan-experimental")]
    gpu_canvas: Option<ExactGpuCanvas<super::ContextVulkan>>,
    #[cfg(feature = "native-ore-vulkan-experimental")]
    standalone_ore_command: Option<NonNull<c_void>>,
    target: rcp<RenderTargetVulkanImpl>,
    resources: TargetResources,
    width: u32,
    height: u32,
    frame_number: u64,
    active_frame: bool,
    target_preserved: bool,
    frame_recovery_error: Option<String>,
    #[cfg(test)]
    fail_next_finish: bool,
    #[cfg(test)]
    readback_count: usize,
    adapter_name: String,
    presentation_extensions_enabled: bool,
    #[cfg(target_os = "android")]
    surface: Option<super::android_surface::AndroidSurface>,
    #[cfg(target_os = "android")]
    pending_surface: Option<bool>,
    /// Whether the device imports Android hardware buffers with Y'CbCr
    /// conversion; the converter is created on the first video frame.
    #[cfg(target_os = "android")]
    hardware_buffer_import: bool,
    #[cfg(target_os = "android")]
    hardware_buffers: Option<HardwareBufferConverter>,
}

impl VulkanProductBackend {
    pub(crate) fn new(width: u32, height: u32) -> Result<Self, RendererError> {
        Self::new_with_pipeline_cache(width, height, &[])
    }

    pub(crate) fn new_with_pipeline_cache(
        width: u32,
        height: u32,
        data: &[u8],
    ) -> Result<Self, RendererError> {
        if width == 0 || height == 0 {
            return Err(RendererError::InvalidTextureExtent {
                label: "Vulkan target",
                width,
                height,
                max_dimension: u32::MAX,
            });
        }
        let entry = load_vulkan_entry()?;
        let (instance, get_instance_proc_addr, instance_api_version, surface_extensions_enabled) =
            create_instance(&entry)?;
        let (physical_device, queue_family_index) = select_physical_device(&instance)?;
        let properties = unsafe { instance.get_physical_device_properties(physical_device) };
        let adapter_name = unsafe { CStr::from_ptr(properties.device_name.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        let (device, features, presentation_extensions_enabled, hardware_buffer_import) =
            create_device(
                &instance,
                physical_device,
                queue_family_index,
                // Core features require both the instance request and device support.
                instance_api_version.min(properties.api_version),
                surface_extensions_enabled,
                true, // The product starts offscreen; Android presentation is optional.
            )?;
        #[cfg(not(target_os = "android"))]
        let _ = hardware_buffer_import;
        let queue = unsafe { device.get_device_queue(queue_family_index, 0) };
        let context = unsafe {
            super::render_context_vulkan_decl::MakeContext(
                instance.handle(),
                physical_device,
                device.handle(),
                features,
                get_instance_proc_addr,
                ContextOptions {
                    pipelineCacheData: data,
                    ..ContextOptions::default()
                },
            )
        };
        let Some(mut context) = context else {
            // Failed initialization has released its context-owned objects.
            // These ash handles are still owned by this constructor, not yet
            // by VulkanProductBackend::drop, and have no automatic native Drop.
            unsafe {
                device.destroy_device(None);
                instance.destroy_instance(None);
            }
            return Err(RendererError::Device(
                "exact Vulkan context admission failed".into(),
            ));
        };
        #[cfg(feature = "rive-decoders")]
        crate::exact_source_adapter::install_bitmap_decoder(context.as_mut());
        let context_ref = unsafe { Pin::get_unchecked_mut(context.as_mut()) };
        let implementation =
            unsafe { &mut *context_ref.static_impl_cast::<RenderContextVulkanImpl>() };
        unsafe { implementation.setCanvasQueue(queue, queue_family_index) };
        let target = implementation.makeRenderTarget(width, height, TARGET_FORMAT, TARGET_USAGE);
        if !target.operator_bool() {
            return Err(RendererError::Device(
                "exact Vulkan render-target creation failed".into(),
            ));
        }
        let memory_properties =
            unsafe { instance.get_physical_device_memory_properties(physical_device) };
        let resources = create_target_resources(
            &device,
            &memory_properties,
            queue_family_index,
            width,
            height,
        )?;
        Ok(Self {
            entry,
            instance,
            physical_device,
            device,
            queue,
            queue_family_index,
            context: Some(context),
            #[cfg(feature = "native-ore-vulkan-experimental")]
            gpu_canvas: None,
            #[cfg(feature = "native-ore-vulkan-experimental")]
            standalone_ore_command: None,
            target,
            resources,
            width,
            height,
            frame_number: 0,
            active_frame: false,
            target_preserved: false,
            frame_recovery_error: None,
            #[cfg(test)]
            fail_next_finish: false,
            #[cfg(test)]
            readback_count: 0,
            adapter_name,
            presentation_extensions_enabled,
            #[cfg(target_os = "android")]
            surface: None,
            #[cfg(target_os = "android")]
            pending_surface: None,
            #[cfg(target_os = "android")]
            hardware_buffer_import,
            #[cfg(target_os = "android")]
            hardware_buffers: None,
        })
    }

    /// A texture the renderer samples like a decoded image and a hardware
    /// buffer conversion draws into: the RGBA8 format and single level decoded
    /// images use, plus color-attachment usage.
    #[cfg(target_os = "android")]
    pub(crate) fn make_frame_texture(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<
        rcp<
            crate::mechanical_port::source::renderer::include::rive::renderer::texture_hpp::Texture,
        >,
        RendererError,
    > {
        let context = unsafe { Pin::get_unchecked_mut(self.context_pin()) };
        let implementation = unsafe { &mut *context.static_impl_cast::<RenderContextVulkanImpl>() };
        let texture = implementation.m_vk.makeTexture2D(
            vk::ImageCreateInfo::default()
                .format(HardwareBufferConverter::TARGET_FORMAT)
                .extent(vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                })
                .mip_levels(1)
                .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::COLOR_ATTACHMENT),
            Some(c"hardware buffer frame"),
        );
        let created = unsafe { texture.get().as_ref() }
            .is_some_and(|texture| texture.vkImageView() != vk::ImageView::null());
        if !created {
            return Err(RendererError::Device(
                "create Vulkan hardware buffer frame texture".into(),
            ));
        }
        Ok(unsafe {
            crate::mechanical_port::source::include::rive::refcnt_hpp::static_rcp_cast(texture)
        })
    }

    /// Convert the picture in `buffer` into the texture behind `image`, which
    /// `make_frame_texture` created at the region's display extent and no
    /// one else holds. The conversion completes before this returns.
    ///
    /// # Safety
    /// `buffer` is a live AHardwareBuffer whose producer has finished writing
    /// it, and `image` was created by this backend's `make_frame_texture`.
    #[cfg(target_os = "android")]
    pub(crate) unsafe fn convert_hardware_buffer(
        &mut self,
        buffer: NonNull<c_void>,
        region: FrameRegion,
        color: Option<VideoColor>,
        image: &RiveRenderImageHandle,
    ) -> Result<(), RendererError> {
        if self.active_frame {
            return Err(RendererError::Device(
                "cannot convert a video frame while recording a frame".into(),
            ));
        }
        if !self.hardware_buffer_import {
            return Err(RendererError::Unsupported(
                "Vulkan Android hardware buffer import",
            ));
        }
        let texture = image.source().refTexture();
        // SAFETY: make_frame_texture published a Vulkan Texture2D, which
        // begins with its renderer texture base.
        let Some(texture) = (unsafe {
            texture
                .get()
                .cast::<super::vkutil_decl::Texture2D>()
                .as_ref()
        }) else {
            return Err(RendererError::InvalidImageUpload(
                "hardware buffer frame has no texture".into(),
            ));
        };
        if self.hardware_buffers.is_none() {
            self.hardware_buffers = Some(unsafe {
                HardwareBufferConverter::new(
                    &self.instance,
                    &self.device,
                    self.queue,
                    self.queue_family_index,
                )
            }?);
        }
        let converter = self
            .hardware_buffers
            .as_mut()
            .expect("converter created above");
        unsafe { converter.convert(buffer, region, color, texture.vkImageView()) }?;
        // The conversion's render pass leaves the texture ready to sample.
        texture.overrideLastAccess(ImageAccess {
            pipelineStages: vk::PipelineStageFlags::FRAGMENT_SHADER,
            accessMask: vk::AccessFlags::SHADER_READ,
            layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        });
        Ok(())
    }

    #[cfg(target_os = "android")]
    pub(crate) fn pixel_extent(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn vulkan_context(&mut self) -> &super::vulkan_context_decl::VulkanContext {
        let context = unsafe {
            Pin::get_unchecked_mut(self.context.as_mut().expect("live context").as_mut())
        };
        // The retained context was constructed by the Vulkan implementation.
        unsafe { &*context.static_impl_cast::<RenderContextVulkanImpl>() }.vulkanContext()
    }

    fn advance_safe_frame_to_current(&mut self) {
        let standalone_ore_active = {
            #[cfg(feature = "native-ore-vulkan-experimental")]
            {
                self.standalone_ore_command.is_some()
            }
            #[cfg(not(feature = "native-ore-vulkan-experimental"))]
            {
                false
            }
        };
        let has_pending_surface = {
            #[cfg(target_os = "android")]
            {
                self.pending_surface.is_some()
            }
            #[cfg(not(target_os = "android"))]
            {
                false
            }
        };
        if !can_reclaim_completed_resources(
            self.active_frame,
            self.frame_recovery_error.is_some(),
            standalone_ore_active,
            has_pending_surface,
        ) {
            return;
        }
        let frame = self.frame_number;
        let manager = self.vulkan_context().manager().clone();
        manager.advanceFrameNumber(frame, frame);
    }

    /// Reclaims any retired Vulkan allocations once no frame, standalone ORE
    /// recording, or surface submission is in flight.
    pub(crate) fn reclaim_completed_resources(&mut self) {
        self.advance_safe_frame_to_current();
    }

    pub(crate) fn purgatory_len(&mut self) -> usize {
        self.vulkan_context().manager().purgatory_len()
    }

    pub(crate) fn pipeline_cache_seeded(&mut self) -> bool {
        self.vulkan_context().pipelineCacheSeeded()
    }

    pub(crate) fn pipeline_cache_data_size(&mut self) -> usize {
        self.vulkan_context().pipelineCacheDataSize()
    }

    pub(crate) fn try_pipeline_cache_data_size(&mut self) -> Result<usize, RendererError> {
        self.vulkan_context()
            .tryPipelineCacheDataSize()
            .map_err(|result| {
                RendererError::Device(format!("vkGetPipelineCacheData size query failed: {result:?}"))
            })
    }

    pub(crate) fn try_pipeline_cache_data_up_to(
        &mut self,
        capacity: usize,
    ) -> Result<Result<Vec<u8>, usize>, (usize, RendererError)> {
        self.vulkan_context()
            .tryPipelineCacheDataUpTo(capacity)
            .map_err(|(last_size, result)| {
                (
                    last_size,
                    RendererError::Device(format!("vkGetPipelineCacheData failed: {result:?}")),
                )
            })
    }

    pub(crate) fn pipeline_cache_data(&mut self, merge_with: &[u8]) -> Vec<u8> {
        self.vulkan_context().pipelineCacheData(merge_with)
    }

    pub(crate) fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    /// The device's Vulkan version and whether the renderer draws with pipeline
    /// dynamic state, so a pixel test can say which branch it ran.
    #[cfg(test)]
    pub(crate) fn device_report_for_test(&self) -> (u32, bool) {
        let properties = unsafe {
            self.instance
                .get_physical_device_properties(self.physical_device)
        };
        let dynamic_state = self
            .context
            .as_ref()
            .expect("live Vulkan context")
            .m_impl
            .contract()
            .renderContextImpl()
            .platformFeatures()
            .supportsPipelineDynamicState;
        (properties.api_version, dynamic_state)
    }

    /// # Safety
    /// `window` must point to a live ANativeWindow with no other producer. The
    /// caller must serialize this operation with rendering on the native lane.
    #[cfg(target_os = "android")]
    pub(crate) unsafe fn attach_android_surface(
        &mut self,
        window: NonNull<c_void>,
        requested: vk::Extent2D,
        native_premultiplied_alpha: bool,
    ) -> Result<(), RendererError> {
        if self.active_frame {
            return Err(RendererError::Device(
                "cannot replace surface during a frame".into(),
            ));
        }
        if !self.presentation_extensions_enabled {
            return Err(RendererError::Unsupported(
                "Android Vulkan presentation extensions",
            ));
        }
        // Android permits only one VkSurfaceKHR per window, including when
        // reattaching the same window. Retire the old owner before creation.
        self.retire_surface();
        self.surface = Some(unsafe {
            super::android_surface::AndroidSurface::new(
                &self.entry,
                &self.instance,
                &self.device,
                self.physical_device,
                self.queue_family_index,
                window,
                requested,
                native_premultiplied_alpha,
            )?
        });
        if let Some(config) = self.surface.as_ref().and_then(|surface| surface.config) {
            if let Err(error) = self.resize(config.extent.width, config.extent.height) {
                self.retire_surface();
                return Err(error);
            }
        }
        Ok(())
    }

    #[cfg(target_os = "android")]
    pub(crate) fn detach_android_surface(&mut self) -> Result<(), RendererError> {
        if self.active_frame {
            return Err(RendererError::Device(
                "cannot detach surface during a frame".into(),
            ));
        }
        self.retire_surface();
        Ok(())
    }

    #[cfg(feature = "native-ore-vulkan-experimental")]
    fn gpu_canvas_mut(
        &mut self,
    ) -> Result<&mut ExactGpuCanvas<super::ContextVulkan>, GpuCanvasError> {
        if self.gpu_canvas.is_none() {
            let ore_context = unsafe { Pin::get_unchecked_mut(self.context_pin()) }.oreExecutable();
            let mut ore_context = NonNull::new(ore_context)
                .ok_or_else(|| GpuCanvasError::new("exact Vulkan ORE context is unavailable"))?;
            let context = match unsafe { ore_context.as_mut() } {
                OreContext::Vulkan(context) => Rc::clone(context),
                #[allow(unreachable_patterns)]
                _ => {
                    return Err(GpuCanvasError::new(
                        "exact Vulkan RenderContext returned a foreign ORE context",
                    ));
                }
            };
            self.gpu_canvas = Some(ExactGpuCanvas::new_shared(
                context,
                GpuCanvasShaderProfile::TrustedVulkanSpirV,
            )?);
        }
        Ok(self
            .gpu_canvas
            .as_mut()
            .expect("initialized source-owned Vulkan ORE context"))
    }

    #[cfg(test)]
    pub(crate) fn fail_next_finish_for_test(&mut self) {
        self.fail_next_finish = true;
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) -> Result<(), RendererError> {
        if width == 0 || height == 0 {
            return Err(RendererError::InvalidTextureExtent {
                label: "Vulkan target",
                width,
                height,
                max_dimension: u32::MAX,
            });
        }
        if self.active_frame {
            return Err(RendererError::Device(
                "cannot resize an active exact Vulkan frame".into(),
            ));
        }
        if width == self.width && height == self.height {
            return Ok(());
        }
        unsafe {
            self.device.device_wait_idle().map_err(|error| {
                RendererError::Device(format!("wait to resize Vulkan target: {error:?}"))
            })?;
        }
        let target = {
            let context = unsafe { Pin::get_unchecked_mut(self.context_pin()) };
            let implementation =
                unsafe { &mut *context.static_impl_cast::<RenderContextVulkanImpl>() };
            implementation.makeRenderTarget(width, height, TARGET_FORMAT, TARGET_USAGE)
        };
        if !target.operator_bool() {
            return Err(RendererError::Device(
                "exact Vulkan render-target resize failed".into(),
            ));
        }
        let memory_properties = unsafe {
            self.instance
                .get_physical_device_memory_properties(self.physical_device)
        };
        let resources = create_target_resources(
            &self.device,
            &memory_properties,
            self.queue_family_index,
            width,
            height,
        )?;

        let mut old_target = std::mem::replace(&mut self.target, target);
        let old_resources = std::mem::replace(&mut self.resources, resources);
        self.width = width;
        self.height = height;
        old_target.operator_assign_null();
        unsafe { destroy_target_resources(&self.device, &old_resources) };
        Ok(())
    }

    fn flush_target(&mut self, frame_number: u64) -> Result<vk::CommandBuffer, RendererError> {
        if !self.active_frame || frame_number != self.frame_number {
            return Err(RendererError::Device(
                "exact Vulkan frame ownership mismatch".into(),
            ));
        }
        #[cfg(feature = "native-ore-vulkan-experimental")]
        self.gpu_canvas
            .as_mut()
            .expect("active ORE frame")
            .end_frame();
        let target = self.target.get().cast();
        let command = self.resources.command_buffer;
        let external_command = NonNull::new(command.as_raw() as usize as *mut c_void)
            .ok_or_else(|| RendererError::Device("null Vulkan command buffer".into()))?;
        let resources = FlushResources {
            renderTarget: target,
            externalCommandBuffer: external_command.as_ptr(),
            currentFrameNumber: frame_number,
            safeFrameNumber: frame_number.saturating_sub(1),
        };
        let context = unsafe { Pin::get_unchecked_mut(self.context_pin()) };
        unsafe { context.flushExecutable(&resources) };
        Ok(command)
    }

    fn finish_target(&mut self, frame_number: u64, readback: bool) -> Result<(), RendererError> {
        let command = self.flush_target(frame_number)?;
        if readback {
            #[cfg(test)]
            {
                self.readback_count += 1;
            }
            let transfer = ImageAccess {
                pipelineStages: vk::PipelineStageFlags::TRANSFER,
                accessMask: vk::AccessFlags::TRANSFER_READ,
                layout: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            };
            let image = self.target_mut().accessTargetImage(
                command,
                transfer,
                ImageAccessAction::preserveContents,
            );
            let copy = vk::BufferImageCopy::default()
                .image_subresource(
                    vk::ImageSubresourceLayers::default()
                        .aspect_mask(vk::ImageAspectFlags::COLOR)
                        .layer_count(1),
                )
                .image_extent(vk::Extent3D {
                    width: self.width,
                    height: self.height,
                    depth: 1,
                });
            unsafe {
                self.device.cmd_copy_image_to_buffer(
                    command,
                    image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    self.resources.readback,
                    &[copy],
                );
                self.device.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::HOST,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[vk::BufferMemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(vk::AccessFlags::HOST_READ)
                        .buffer(self.resources.readback)
                        .size(vk::WHOLE_SIZE)],
                    &[],
                );
            }
        }
        if let Err(finish_error) = self.finish_submission(command) {
            if let Err(recovery_error) = self.recover_failed_submission() {
                let recovery_error = recovery_error.to_string();
                self.frame_recovery_error = Some(recovery_error.clone());
                return Err(RendererError::Device(format!(
                    "{finish_error}; Vulkan frame recovery failed: {recovery_error}"
                )));
            }
            return Err(finish_error);
        }
        self.active_frame = false;
        self.advance_safe_frame_to_current();
        Ok(())
    }

    #[cfg(target_os = "android")]
    fn retire_surface(&mut self) {
        self.pending_surface = None;
        self.surface.take();
    }

    // Direct/headless frames and standalone GPU-canvas work share the resource
    // manager and target with surface submissions. They must drain before pool
    // reuse or advancing the safe frame number, even outside C API admission.
    fn wait_surface_submission(&mut self) -> Result<(), RendererError> {
        #[cfg(target_os = "android")]
        if let Some(swapchain) = self.surface.as_mut().and_then(|s| s.swapchain.as_mut()) {
            swapchain.wait_submission().map_err(|error| {
                RendererError::Device(format!("drain Android Vulkan surface: {error:?}"))
            })?;
        }
        Ok(())
    }

    #[cfg(target_os = "android")]
    pub(crate) fn drain_surface_frame(&mut self) -> Result<(), RendererError> {
        self.wait_surface_submission()?;
        self.pending_surface = None;
        self.advance_safe_frame_to_current();
        Ok(())
    }

    #[cfg(target_os = "android")]
    pub(crate) fn prepare_surface_frame(
        &mut self,
    ) -> Result<crate::native_vulkan::NativeVulkanSurfaceAdmission, RendererError> {
        if self.active_frame {
            return Err(RendererError::Device(
                "cannot admit an active Vulkan frame".into(),
            ));
        }
        if let Some(error) = &self.frame_recovery_error {
            return Err(RendererError::Device(format!(
                "exact Vulkan frame synchronization is unavailable: {error}"
            )));
        }
        let was_pending = self.pending_surface.is_some();
        let surface = self.surface.as_mut().ok_or(RendererError::Unsupported(
            "attached Android Vulkan surface",
        ))?;
        let admission = super::surface_swapchain::prepare_surface_frame(
            surface.swapchain.as_mut(),
            &mut self.pending_surface,
        )
        .map_err(|error| {
            RendererError::Device(format!("admit Android Vulkan surface: {error:?}"))
        })?;
        if was_pending && self.pending_surface.is_none() {
            self.advance_safe_frame_to_current();
        }
        Ok(admission)
    }

    /// Completes a frame with GPU transfer and presentation, reporting surface
    /// availability and suboptimal presentation separately.
    #[cfg(target_os = "android")]
    pub(crate) fn finish_surface_frame(
        &mut self,
        frame_number: u64,
    ) -> Result<crate::native_vulkan::NativeVulkanPresentation, RendererError> {
        use super::surface_swapchain::surface_requires_reattachment;
        use super::surface_transfer::SurfaceTransfer;
        use crate::native_vulkan::NativeVulkanPresentation;
        if self.pending_surface.is_some() {
            return Err(RendererError::Device(
                "poll pending surface completion before submitting another frame".into(),
            ));
        }
        let config = self
            .surface
            .as_ref()
            .and_then(|surface| surface.config)
            .ok_or(RendererError::Unsupported("active Android Vulkan surface"))?;
        if config.extent.width != self.width
            || config.extent.height != self.height
            || self.width > i32::MAX as u32
            || self.height > i32::MAX as u32
        {
            return Err(RendererError::Unsupported(
                "surface and render-target extent agreement",
            ));
        }
        let source_features = unsafe {
            self.instance
                .get_physical_device_format_properties(self.physical_device, TARGET_FORMAT)
        }
        .optimal_tiling_features;
        let destination_features = unsafe {
            self.instance
                .get_physical_device_format_properties(self.physical_device, config.format.format)
        }
        .optimal_tiling_features;
        let transfer = SurfaceTransfer::choose(
            TARGET_FORMAT,
            config.format.format,
            source_features,
            destination_features,
        )?;
        let acquired = self
            .surface
            .as_mut()
            .and_then(|surface| surface.swapchain.as_mut())
            .expect("configured surface has a swapchain")
            .acquire(0);
        let acquired = match acquired {
            Ok(Some(image)) => image,
            Ok(None) => {
                self.finish_target(frame_number, false)?;
                return Ok(NativeVulkanPresentation::Unavailable);
            }
            Err(error) => {
                self.retire_surface();
                if surface_requires_reattachment(error) {
                    self.finish_target(frame_number, false)?;
                    return Ok(NativeVulkanPresentation::Reattach);
                }
                return Err(RendererError::Device(format!(
                    "acquire Android Vulkan surface: {error:?}"
                )));
            }
        };
        // After acquisition every failure retires its semaphore owner. The
        // owner's Drop waits pending native work before the command pool can be
        // reused or destroyed, including failed submission/presentation.
        let mut surface_changed = false;
        let result = (|| {
            let command = self.flush_target(frame_number)?;
            let source = self.target_mut().accessTargetImage(
                command,
                ImageAccess {
                    pipelineStages: vk::PipelineStageFlags::TRANSFER,
                    accessMask: vk::AccessFlags::TRANSFER_READ,
                    layout: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                },
                ImageAccessAction::preserveContents,
            );
            unsafe {
                transfer.record(&self.device, command, source, acquired.image, config.extent);
                SurfaceTransfer::release_for_present(&self.device, command, acquired.image);
                self.device.end_command_buffer(command).map_err(|error| {
                    RendererError::Device(format!("end Vulkan surface frame: {error:?}"))
                })?;
            }
            let swapchain = self
                .surface
                .as_mut()
                .and_then(|surface| surface.swapchain.as_mut())
                .expect("acquired surface is retained");
            let suboptimal =
                unsafe { swapchain.submit_and_present(self.queue, command) }.map_err(|error| {
                    surface_changed = surface_requires_reattachment(error);
                    RendererError::Device(format!("present Android Vulkan surface: {error:?}"))
                })?;
            Ok(suboptimal)
        })();
        match result {
            Ok(suboptimal) => {
                self.active_frame = false;
                self.pending_surface = Some(suboptimal);
                Ok(NativeVulkanPresentation::Submitted)
            }
            Err(error) => {
                self.retire_surface();
                if let Err(recovery) = self.recover_failed_submission() {
                    self.frame_recovery_error = Some(recovery.to_string());
                    return Err(recovery);
                }
                if surface_changed {
                    // The scene was flushed and submitted before presentation
                    // rejected the surface; recovery has drained that submission.
                    self.active_frame = false;
                    return Ok(NativeVulkanPresentation::Reattach);
                }
                Err(error)
            }
        }
    }

    fn context_pin(&mut self) -> Pin<&mut RenderContext> {
        self.context.as_mut().expect("live Vulkan context").as_mut()
    }

    fn target_mut(&mut self) -> &mut RenderTargetVulkanImpl {
        unsafe { &mut *self.target.get() }
    }

    fn read_pixels(&self) -> Result<Vec<u8>, RendererError> {
        let byte_len = usize::try_from(u64::from(self.width) * u64::from(self.height) * 4)
            .map_err(|_| RendererError::Map("Vulkan readback size overflow".into()))?;
        let mapped = unsafe {
            self.device
                .map_memory(
                    self.resources.readback_memory,
                    0,
                    byte_len as u64,
                    vk::MemoryMapFlags::empty(),
                )
                .map_err(|error| RendererError::Map(format!("map Vulkan readback: {error:?}")))?
        };
        let source = unsafe { std::slice::from_raw_parts(mapped.cast::<u8>(), byte_len) };
        let mut pixels = vec![0; byte_len];
        let stride = self.width as usize * 4;
        for y in 0..self.height as usize {
            let source_row = &source[y * stride..][..stride];
            let target_row = &mut pixels[y * stride..][..stride];
            target_row.copy_from_slice(source_row);
            for pixel in target_row.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
        }
        unsafe { self.device.unmap_memory(self.resources.readback_memory) };
        Ok(pixels)
    }

    fn finish_submission(&mut self, command: vk::CommandBuffer) -> Result<(), RendererError> {
        unsafe {
            self.device
                .end_command_buffer(command)
                .map_err(|error| RendererError::Device(format!("end Vulkan frame: {error:?}")))?;
            self.device
                .reset_fences(&[self.resources.fence])
                .map_err(|error| RendererError::Device(format!("reset Vulkan fence: {error:?}")))?;
            #[cfg(test)]
            if std::mem::take(&mut self.fail_next_finish) {
                return Err(RendererError::Device(
                    "injected exact Vulkan submit failure".into(),
                ));
            }
            self.device
                .queue_submit(
                    self.queue,
                    &[vk::SubmitInfo::default().command_buffers(&[command])],
                    self.resources.fence,
                )
                .map_err(|error| {
                    RendererError::Device(format!("submit Vulkan frame: {error:?}"))
                })?;
            self.device
                .wait_for_fences(&[self.resources.fence], true, u64::MAX)
                .map_err(|error| {
                    RendererError::Device(format!("complete Vulkan frame: {error:?}"))
                })?;
        }
        Ok(())
    }

    fn recover_failed_submission(&mut self) -> Result<(), RendererError> {
        unsafe {
            self.device.device_wait_idle().map_err(|error| {
                RendererError::Device(format!("wait to recover failed Vulkan frame: {error:?}"))
            })?;
            let old_fence = std::mem::replace(&mut self.resources.fence, vk::Fence::null());
            self.device.destroy_fence(old_fence, None);
            self.resources.fence = self
                .device
                .create_fence(
                    &vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED),
                    None,
                )
                .map_err(|error| {
                    RendererError::Device(format!(
                        "recreate fence after failed Vulkan frame: {error:?}"
                    ))
                })?;
        }
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    static TESTING_VK_GET_INSTANCE_PROC_ADDR: std::cell::Cell<Option<vk::PFN_vkGetInstanceProcAddr>> = const { std::cell::Cell::new(None) };
}

fn load_vulkan_entry() -> Result<ash::Entry, RendererError> {
    #[cfg(test)]
    if let Some(get_instance_proc_addr) = TESTING_VK_GET_INSTANCE_PROC_ADDR.with(|slot| slot.get())
    {
        // Test loader functions live for the entire process, like a loaded library.
        return Ok(unsafe {
            ash::Entry::from_static_fn(ash::StaticFn {
                get_instance_proc_addr,
            })
        });
    }
    match unsafe { ash::Entry::load() } {
        Ok(entry) => Ok(entry),
        Err(system_error) => {
            #[cfg(target_os = "macos")]
            {
                let mut candidates = Vec::new();
                if let Some(path) = std::env::var_os("NUXIE_MOLTENVK_LIBRARY") {
                    candidates.push(PathBuf::from(path));
                }
                if let Some(paths) = std::env::var_os("DYLD_LIBRARY_PATH") {
                    candidates.extend(
                        std::env::split_paths(&paths)
                            .map(|directory| directory.join("libMoltenVK.dylib")),
                    );
                }
                let mut failures = Vec::new();
                for candidate in candidates {
                    if !candidate.is_file() {
                        continue;
                    }
                    match unsafe { ash::Entry::load_from(&candidate) } {
                        Ok(entry) => return Ok(entry),
                        Err(error) => failures.push(format!("{}: {error}", candidate.display())),
                    }
                }
                return Err(RendererError::Adapter(format!(
                    "load Vulkan ({system_error}); pinned MoltenVK candidates failed: {}",
                    if failures.is_empty() {
                        "none found".to_owned()
                    } else {
                        failures.join("; ")
                    }
                )));
            }
            #[cfg(not(target_os = "macos"))]
            {
                Err(RendererError::Adapter(format!(
                    "load Vulkan: {system_error}"
                )))
            }
        }
    }
}

impl ExactSourceBackend for VulkanProductBackend {
    fn ore_target_desc(&self) -> nux_ore_metal::context::TargetDesc {
        let target = unsafe { &*self.target.get() };
        super::ore_context_vulkan_decl::targetDescFor(&target.base)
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

    fn prepare_standalone_canvas_flush(&mut self) -> Result<(u64, u64), RendererError> {
        if let Some(error) = &self.frame_recovery_error {
            return Err(RendererError::Device(format!(
                "exact Vulkan frame synchronization is unavailable: {error}"
            )));
        }
        let in_flight_recording = self.active_frame || {
            #[cfg(feature = "native-ore-vulkan-experimental")]
            {
                self.standalone_ore_command.is_some()
            }
            #[cfg(not(feature = "native-ore-vulkan-experimental"))]
            {
                false
            }
        };
        if !in_flight_recording {
            self.wait_surface_submission()?;
        }
        Ok(standalone_canvas_frame_numbers(
            &mut self.frame_number,
            in_flight_recording,
        ))
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), RendererError> {
        VulkanProductBackend::resize(self, width, height)
    }

    fn begin_frame(&mut self, clear_color: u32, mode: RenderMode) -> Result<u64, RendererError> {
        #[cfg(feature = "native-ore-vulkan-experimental")]
        self.gpu_canvas_mut()
            .map_err(|error| RendererError::Device(error.to_string()))?;
        if let Some(error) = &self.frame_recovery_error {
            return Err(RendererError::Device(format!(
                "exact Vulkan frame synchronization is unavailable: {error}"
            )));
        }
        if self.active_frame {
            return Err(RendererError::Device(
                "exact Vulkan context already has an active frame".into(),
            ));
        }
        self.wait_surface_submission()?;
        unsafe {
            self.device
                .wait_for_fences(&[self.resources.fence], true, u64::MAX)
                .map_err(|error| RendererError::Device(format!("wait Vulkan frame: {error:?}")))?;
            self.device
                .reset_command_pool(
                    self.resources.command_pool,
                    vk::CommandPoolResetFlags::empty(),
                )
                .map_err(|error| RendererError::Device(format!("reset Vulkan frame: {error:?}")))?;
            self.device
                .begin_command_buffer(
                    self.resources.command_buffer,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|error| RendererError::Device(format!("begin Vulkan frame: {error:?}")))?;
        }
        let image = self.resources.image;
        let image_view = self.resources.image_view;
        let last_access = self.target_mut().targetLastAccess().to_owned();
        unsafe {
            self.target_mut()
                .setTargetImageView(image_view, image, last_access)
        };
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
        let context = unsafe { Pin::get_unchecked_mut(self.context_pin()) };
        context.beginFrameExecutable(&descriptor);
        self.frame_number = self.frame_number.wrapping_add(1);
        #[cfg(feature = "native-ore-vulkan-experimental")]
        unsafe {
            self.gpu_canvas
                .as_mut()
                .expect("initialized ORE context")
                .begin_frame_external(
                    self.frame_number.saturating_sub(1),
                    self.frame_number,
                    NonNull::new(self.resources.command_buffer.as_raw() as usize as *mut c_void)
                        .expect("recording Vulkan command buffer"),
                );
        }
        self.active_frame = true;
        Ok(self.frame_number)
    }

    fn finish_frame(&mut self, frame_number: u64) -> Result<Vec<u8>, RendererError> {
        self.finish_target(frame_number, true)?;
        self.read_pixels()
    }

    fn finish_frame_without_readback(&mut self, frame_number: u64) -> Result<(), RendererError> {
        self.finish_target(frame_number, false)
    }

    fn abort_frame(&mut self) {
        if self.active_frame {
            #[cfg(feature = "native-ore-vulkan-experimental")]
            self.gpu_canvas
                .as_mut()
                .expect("active ORE frame")
                .end_frame();
            unsafe { Pin::get_unchecked_mut(self.context_pin()) }.abortFrameExecutable();
            self.active_frame = false;
        }
    }

    #[cfg(feature = "native-ore-vulkan-experimental")]
    fn gpu_canvas_shader_profile(&self) -> GpuCanvasShaderProfile {
        GpuCanvasShaderProfile::TrustedVulkanSpirV
    }

    #[cfg(feature = "native-ore-vulkan-experimental")]
    fn make_gpu_canvas_shader_artifact(
        &mut self,
        artifact: &GpuCanvasShaderArtifact,
        execution_anchor: Rc<dyn Any>,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.gpu_canvas_mut()?
            .make_shader_artifact(artifact, execution_anchor)
    }

    #[cfg(feature = "native-ore-vulkan-experimental")]
    fn make_gpu_canvas_shader_occurrence(
        &mut self,
        prepared: &Arc<dyn RenderGpuCanvasShader>,
        execution_anchor: Rc<dyn Any>,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.gpu_canvas_mut()?
            .make_shader_occurrence(prepared, execution_anchor)
    }

    #[cfg(feature = "native-ore-vulkan-experimental")]
    fn make_gpu_canvas_image_with_pipelines(
        &mut self,
        pipelines: &[GpuCanvasPipelineShaders],
        plan: &GpuCanvasPlan,
        execution_anchor: Rc<dyn Any>,
    ) -> Result<RiveRenderImageHandle, GpuCanvasError> {
        let canvas = unsafe { Pin::get_unchecked_mut(self.context_pin()) }
            .makeRenderCanvasExecutable(plan.width, plan.height);
        if !canvas.operator_bool() {
            return Err(GpuCanvasError::new(
                "exact Vulkan failed to create a GPU-canvas render target",
            ));
        }

        if self.active_frame {
            return self.gpu_canvas_mut()?.execute_current_frame(
                &canvas,
                pipelines,
                plan,
                &execution_anchor,
            );
        }
        self.wait_surface_submission()
            .map_err(|error| GpuCanvasError::new(error.to_string()))?;
        let command = {
            let context = unsafe { Pin::get_unchecked_mut(self.context_pin()) };
            let implementation =
                unsafe { &mut *context.static_impl_cast::<RenderContextVulkanImpl>() };
            super::render_context_vulkan_impl::makeCommandBuffer(implementation)
        };
        let command = NonNull::new(command).ok_or_else(|| {
            GpuCanvasError::new("exact Vulkan failed to create a GPU-canvas command buffer")
        })?;

        // ORE and the main renderer share the exact same VulkanContext and
        // GPUResourceManager upstream. Feed both from this product root's one
        // host frame-number stream. Work issued during an active main frame
        // belongs to that frame; standalone synchronous canvas work advances
        // the stream before recording.
        let (safe_frame_number, current_frame_number) =
            gpu_canvas_frame_numbers(&mut self.frame_number, self.active_frame);

        let execution = (|| {
            let gpu_canvas = self.gpu_canvas_mut()?;
            unsafe {
                gpu_canvas.begin_frame_external(safe_frame_number, current_frame_number, command)
            };
            let result =
                gpu_canvas.execute_current_frame(&canvas, pipelines, plan, &execution_anchor);
            gpu_canvas.end_frame();
            result
        })();

        // Pinned Vulkan owns this submission/free path. It runs even when the
        // authored pass is rejected after beginFrame, exactly as the source
        // canvas pre-pass must release its command-buffer allocation.
        {
            let context = unsafe { Pin::get_unchecked_mut(self.context_pin()) };
            let implementation =
                unsafe { &mut *context.static_impl_cast::<RenderContextVulkanImpl>() };
            unsafe {
                super::render_context_vulkan_impl::commitCommandBuffer(
                    implementation,
                    command.as_ptr(),
                )
            };
        }
        execution
    }
}

fn can_reclaim_completed_resources(
    active_frame: bool,
    has_recovery_error: bool,
    standalone_ore_active: bool,
    has_pending_surface: bool,
) -> bool {
    !active_frame && !has_recovery_error && !standalone_ore_active && !has_pending_surface
}

fn standalone_canvas_frame_numbers(
    frame_number: &mut u64,
    in_flight_recording: bool,
) -> (u64, u64) {
    if !in_flight_recording {
        *frame_number = frame_number.wrapping_add(1).max(1);
    }
    let current_frame_number = *frame_number;
    (
        current_frame_number,
        current_frame_number.saturating_sub(1),
    )
}

#[cfg(feature = "native-ore-vulkan-experimental")]
fn gpu_canvas_frame_numbers(frame_number: &mut u64, active_frame: bool) -> (u64, u64) {
    if !active_frame {
        *frame_number = frame_number.wrapping_add(1);
    }
    let current_frame_number = *frame_number;
    (current_frame_number.saturating_sub(1), current_frame_number)
}

impl VulkanProductBackend {
    /// Opens a standalone Vulkan ORE command buffer when no main screen frame is
    /// active (used by interleaved ORE segments between offscreen canvas passes).
    pub(crate) fn begin_standalone_ore_frame(&mut self) -> Result<(), RendererError> {
        #[cfg(feature = "native-ore-vulkan-experimental")]
        {
            if self.active_frame || self.standalone_ore_command.is_some() {
                return Ok(());
            }
            self.wait_surface_submission()?;
            let command = {
                let context = unsafe { Pin::get_unchecked_mut(self.context_pin()) };
                let implementation =
                    unsafe { &mut *context.static_impl_cast::<RenderContextVulkanImpl>() };
                super::render_context_vulkan_impl::makeCommandBuffer(implementation)
            };
            let command = NonNull::new(command).ok_or_else(|| {
                RendererError::Device(
                    "exact Vulkan failed to create standalone ORE command buffer".into(),
                )
            })?;
            let (safe_frame_number, current_frame_number) =
                gpu_canvas_frame_numbers(&mut self.frame_number, false);
            let gpu_canvas = self
                .gpu_canvas_mut()
                .map_err(|error| RendererError::Device(error.to_string()))?;
            unsafe {
                gpu_canvas.begin_frame_external(safe_frame_number, current_frame_number, command);
            }
            self.standalone_ore_command = Some(command);
        }
        Ok(())
    }

    /// Commits and releases a standalone Vulkan ORE command buffer opened by
    /// [`Self::begin_standalone_ore_frame`].
    pub(crate) fn end_standalone_ore_frame(&mut self) {
        #[cfg(feature = "native-ore-vulkan-experimental")]
        if let Some(command) = self.standalone_ore_command.take() {
            if let Ok(gpu_canvas) = self.gpu_canvas_mut() {
                gpu_canvas.end_frame();
            }
            let context = unsafe { Pin::get_unchecked_mut(self.context_pin()) };
            let implementation =
                unsafe { &mut *context.static_impl_cast::<RenderContextVulkanImpl>() };
            unsafe {
                super::render_context_vulkan_impl::commitCommandBuffer(
                    implementation,
                    command.as_ptr(),
                );
            }
        }
    }
}

impl Drop for VulkanProductBackend {
    fn drop(&mut self) {
        self.end_standalone_ore_frame();
        self.abort_frame();
        #[cfg(target_os = "android")]
        self.retire_surface();
        unsafe {
            let _ = self.device.device_wait_idle();
        }
        #[cfg(feature = "native-ore-vulkan-experimental")]
        self.gpu_canvas.take();
        #[cfg(target_os = "android")]
        self.hardware_buffers.take();
        self.target.operator_assign_null();
        self.context.take();
        unsafe {
            destroy_target_resources(&self.device, &self.resources);
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
        let _ = (&self.entry, self.physical_device, self.queue_family_index);
    }
}

unsafe fn destroy_target_resources(device: &ash::Device, resources: &TargetResources) {
    unsafe {
        if resources.fence != vk::Fence::null() {
            device.destroy_fence(resources.fence, None);
        }
        if resources.command_pool != vk::CommandPool::null() {
            device.destroy_command_pool(resources.command_pool, None);
        }
        if resources.readback != vk::Buffer::null() {
            device.destroy_buffer(resources.readback, None);
        }
        if resources.readback_memory != vk::DeviceMemory::null() {
            device.free_memory(resources.readback_memory, None);
        }
        if resources.image_view != vk::ImageView::null() {
            device.destroy_image_view(resources.image_view, None);
        }
        if resources.image != vk::Image::null() {
            device.destroy_image(resources.image, None);
        }
        if resources.image_memory != vk::DeviceMemory::null() {
            device.free_memory(resources.image_memory, None);
        }
    }
}

// Unlike ash's convenience enumeration, upstream makes exactly two calls and
// treats VK_INCOMPLETE as failure instead of retrying. Failed counts are never used.
fn enumerate_bootstrap_properties<T: Default + Clone>(
    mut enumerate: impl FnMut(*mut u32, *mut T) -> vk::Result,
) -> Result<Vec<T>, (bool, vk::Result)> {
    let mut count = 0;
    let result = enumerate(&mut count, core::ptr::null_mut());
    if result != vk::Result::SUCCESS {
        return Err((true, result));
    }
    let mut properties = vec![T::default(); count as usize];
    let result = enumerate(&mut count, properties.as_mut_ptr());
    if result != vk::Result::SUCCESS {
        return Err((false, result));
    }
    Ok(properties)
}

fn create_instance(
    entry: &ash::Entry,
) -> Result<(ash::Instance, vk::PFN_vkGetInstanceProcAddr, u32, bool), RendererError> {
    let application_name = CString::new("Nuxie exact Vulkan renderer").unwrap();
    let supported = enumerate_bootstrap_properties(|count, properties| unsafe {
        (entry.fp_v1_0().enumerate_instance_extension_properties)(
            core::ptr::null(),
            count,
            properties,
        )
    })
    .map_err(|(count, error)| {
        RendererError::Adapter(format!(
            "{} Vulkan instance extensions: {error:?}",
            if count { "query count of" } else { "enumerate" }
        ))
    })?;
    // Layer enumeration is required even when this host enables no layers.
    let _layers = enumerate_bootstrap_properties(|count, properties| unsafe {
        (entry.fp_v1_0().enumerate_instance_layer_properties)(count, properties)
    })
    .map_err(|(count, error)| {
        RendererError::Adapter(format!(
            "{} Vulkan instance layers: {error:?}",
            if count { "query count of" } else { "enumerate" }
        ))
    })?;
    let portability = CString::new("VK_KHR_portability_enumeration").unwrap();
    let has_portability = supported.iter().any(|property| unsafe {
        CStr::from_ptr(property.extension_name.as_ptr()) == portability.as_c_str()
    });
    let mut extensions = Vec::new();
    let mut flags = vk::InstanceCreateFlags::empty();
    if has_portability {
        extensions.push(portability.as_ptr());
        flags |= vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR;
    }
    let android_surface_extensions = [
        ash::khr::surface::NAME,
        ash::khr::android_surface::NAME,
        ash::khr::get_surface_capabilities2::NAME,
        ash::ext::surface_maintenance1::NAME,
    ];
    let surface_extensions_enabled = cfg!(target_os = "android")
        && android_surface_extensions.iter().all(|name| {
            supported.iter().any(|property| unsafe {
                CStr::from_ptr(property.extension_name.as_ptr()) == *name
            })
        });
    if surface_extensions_enabled {
        extensions.extend(android_surface_extensions.iter().map(|name| name.as_ptr()));
    }
    let supported_version = unsafe { entry.try_enumerate_instance_version() }
        .map_err(|error| RendererError::Adapter(format!("query Vulkan version: {error:?}")))?
        .unwrap_or(vk::API_VERSION_1_0);
    if supported_version < vk::API_VERSION_1_1 {
        return Err(RendererError::Unsupported("Vulkan 1.1 device"));
    }
    let api_version = supported_version.min(vk::API_VERSION_1_3);
    let application = vk::ApplicationInfo::default()
        .application_name(&application_name)
        .engine_name(&application_name)
        .api_version(api_version);
    let create = vk::InstanceCreateInfo::default()
        .flags(flags)
        .application_info(&application)
        .enabled_extension_names(&extensions);
    let instance = unsafe { entry.create_instance(&create, None) }
        .map_err(|error| RendererError::Adapter(format!("create Vulkan instance: {error:?}")))?;
    Ok((
        instance,
        entry.static_fn().get_instance_proc_addr,
        api_version,
        surface_extensions_enabled,
    ))
}

fn select_physical_device(
    instance: &ash::Instance,
) -> Result<(vk::PhysicalDevice, u32), RendererError> {
    let devices = unsafe { instance.enumerate_physical_devices() }
        .map_err(|error| RendererError::Adapter(format!("enumerate Vulkan devices: {error:?}")))?;
    for preferred_discrete in [true, false] {
        for device in &devices {
            let properties = unsafe { instance.get_physical_device_properties(*device) };
            if properties.api_version < vk::API_VERSION_1_1
                || (preferred_discrete
                    && properties.device_type != vk::PhysicalDeviceType::DISCRETE_GPU)
            {
                continue;
            }
            let families = unsafe { instance.get_physical_device_queue_family_properties(*device) };
            if let Some((index, _)) = families
                .iter()
                .enumerate()
                .find(|(_, family)| family.queue_flags.contains(vk::QueueFlags::GRAPHICS))
            {
                return Ok((*device, index as u32));
            }
        }
    }
    Err(RendererError::Adapter(
        "no Vulkan 1.1 graphics device".into(),
    ))
}

fn create_device(
    instance: &ash::Instance,
    physical_device: vk::PhysicalDevice,
    queue_family_index: u32,
    api_version: u32,
    surface_extensions_enabled: bool,
    headless: bool,
) -> Result<(ash::Device, VulkanFeatures, bool, bool), RendererError> {
    let supported_features = unsafe { instance.get_physical_device_features(physical_device) };
    let requested_features = vk::PhysicalDeviceFeatures::default()
        .independent_blend(supported_features.independent_blend != 0)
        .depth_bias_clamp(supported_features.depth_bias_clamp != 0)
        .fill_mode_non_solid(supported_features.fill_mode_non_solid != 0)
        .sampler_anisotropy(supported_features.sampler_anisotropy != 0)
        .fragment_stores_and_atomics(supported_features.fragment_stores_and_atomics != 0)
        .shader_clip_distance(supported_features.shader_clip_distance != 0)
        .texture_compression_bc(supported_features.texture_compression_bc != 0)
        .texture_compression_astc_ldr(supported_features.texture_compression_astc_ldr != 0)
        .texture_compression_etc2(supported_features.texture_compression_etc2 != 0);
    let supported_extensions = enumerate_bootstrap_properties(|count, properties| unsafe {
        (instance.fp_v1_0().enumerate_device_extension_properties)(
            physical_device,
            core::ptr::null(),
            count,
            properties,
        )
    })
    .unwrap_or_else(|(count, error)| {
        eprintln!(
            "{} Vulkan device extensions: {error:?}; continuing without device extensions.",
            if count {
                "Failed to query count of"
            } else {
                "Failed to enumerate"
            }
        );
        Vec::new()
    });
    let supports = |name: &CStr| {
        supported_extensions
            .iter()
            .any(|property| unsafe { CStr::from_ptr(property.extension_name.as_ptr()) == name })
    };
    let portability = CString::new("VK_KHR_portability_subset").unwrap();
    let raster_order = CString::new("VK_EXT_rasterization_order_attachment_access").unwrap();
    let amd_raster_order = CString::new("VK_AMD_rasterization_order_attachment_access").unwrap();
    let fragment_interlock = CString::new("VK_EXT_fragment_shader_interlock").unwrap();
    let mut extensions = Vec::new();
    let has_portability = supports(&portability);
    if has_portability {
        extensions.push(portability.as_ptr());
    }
    if !headless {
        if !supports(ash::khr::swapchain::NAME) {
            return Err(RendererError::Unsupported("VK_KHR_swapchain"));
        }
        extensions.push(ash::khr::swapchain::NAME.as_ptr());
    }
    let selected_raster_extension = if supports(&raster_order) {
        Some(raster_order.as_c_str())
    } else if supports(&amd_raster_order) {
        Some(amd_raster_order.as_c_str())
    } else {
        None
    };
    if let Some(name) = selected_raster_extension {
        extensions.push(name.as_ptr());
    }
    let mut queried_interlock = vk::PhysicalDeviceFragmentShaderInterlockFeaturesEXT::default();
    let mut queried_features =
        vk::PhysicalDeviceFeatures2::default().push_next(&mut queried_interlock);
    unsafe { instance.get_physical_device_features2(physical_device, &mut queried_features) };
    let has_fragment_interlock =
        supports(&fragment_interlock) && queried_interlock.fragment_shader_pixel_interlock != 0;
    if has_fragment_interlock {
        extensions.push(fragment_interlock.as_ptr());
    }
    let mut raster_features =
        vk::PhysicalDeviceRasterizationOrderAttachmentAccessFeaturesEXT::default()
            .rasterization_order_color_attachment_access(selected_raster_extension.is_some());
    let mut interlock_features = vk::PhysicalDeviceFragmentShaderInterlockFeaturesEXT::default()
        .fragment_shader_pixel_interlock(has_fragment_interlock);
    let mut presentation_features = vk::PhysicalDeviceSwapchainMaintenance1FeaturesEXT::default();
    let presentation_advertised = surface_extensions_enabled
        && supports(ash::khr::swapchain::NAME)
        && supports(ash::ext::swapchain_maintenance1::NAME);
    if presentation_advertised {
        let mut query =
            vk::PhysicalDeviceFeatures2::default().push_next(&mut presentation_features);
        unsafe { instance.get_physical_device_features2(physical_device, &mut query) };
    }
    let presentation_extensions_enabled =
        presentation_advertised && presentation_features.swapchain_maintenance1 != 0;
    if presentation_extensions_enabled {
        if headless {
            extensions.push(ash::khr::swapchain::NAME.as_ptr());
        }
        extensions.push(ash::ext::swapchain_maintenance1::NAME.as_ptr());
    }
    // Android video frames arrive in hardware buffers the renderer imports
    // and converts from YUV; without this support video frames fail.
    let mut ycbcr_features = vk::PhysicalDeviceSamplerYcbcrConversionFeatures::default();
    let hardware_buffer_import = cfg!(target_os = "android")
        && HARDWARE_BUFFER_EXTENSIONS.iter().all(|name| supports(name))
        && {
            let mut query = vk::PhysicalDeviceFeatures2::default().push_next(&mut ycbcr_features);
            unsafe { instance.get_physical_device_features2(physical_device, &mut query) };
            ycbcr_features.sampler_ycbcr_conversion != 0
        };
    if hardware_buffer_import {
        extensions.extend(HARDWARE_BUFFER_EXTENSIONS.iter().map(|name| name.as_ptr()));
    }
    let priority = [1.0f32];
    let queues = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(queue_family_index)
        .queue_priorities(&priority)];
    let mut create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queues)
        .enabled_extension_names(&extensions)
        .enabled_features(&requested_features);
    if selected_raster_extension.is_some() {
        create = create.push_next(&mut raster_features);
    }
    if has_fragment_interlock {
        create = create.push_next(&mut interlock_features);
    }
    if presentation_extensions_enabled {
        create = create.push_next(&mut presentation_features);
    }
    if hardware_buffer_import {
        create = create.push_next(&mut ycbcr_features);
    }
    let device = unsafe { instance.create_device(physical_device, &create, None) }
        .map_err(|error| RendererError::Device(format!("create Vulkan device: {error:?}")))?;
    Ok((
        device,
        VulkanFeatures {
            apiVersion: api_version,
            independentBlend: requested_features.independent_blend != 0,
            fillModeNonSolid: requested_features.fill_mode_non_solid != 0,
            fragmentStoresAndAtomics: requested_features.fragment_stores_and_atomics != 0,
            shaderClipDistance: requested_features.shader_clip_distance != 0,
            samplerAnisotropy: requested_features.sampler_anisotropy != 0,
            depthBiasClamp: requested_features.depth_bias_clamp != 0,
            rasterizationOrderColorAttachmentAccess: selected_raster_extension.is_some(),
            fragmentShaderPixelInterlock: has_fragment_interlock,
            colorWriteEnable: false,
            VK_KHR_portability_subset: has_portability,
            textureCompressionBC: requested_features.texture_compression_bc != 0,
            textureCompressionASTC_LDR: requested_features.texture_compression_astc_ldr != 0,
            textureCompressionETC2: requested_features.texture_compression_etc2 != 0,
        },
        presentation_extensions_enabled,
        hardware_buffer_import,
    ))
}

#[cfg(target_os = "android")]
const HARDWARE_BUFFER_EXTENSIONS: [&CStr; 2] = HardwareBufferConverter::EXTENSIONS;
#[cfg(not(target_os = "android"))]
const HARDWARE_BUFFER_EXTENSIONS: [&CStr; 0] = [];

fn create_target_resources(
    device: &ash::Device,
    memory_properties: &vk::PhysicalDeviceMemoryProperties,
    queue_family_index: u32,
    width: u32,
    height: u32,
) -> Result<TargetResources, RendererError> {
    let mut pending = TargetResourcesGuard::new(device);
    pending.resources.image = unsafe {
        device.create_image(
            &vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(TARGET_FORMAT)
                .extent(vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(TARGET_USAGE)
                .sharing_mode(vk::SharingMode::EXCLUSIVE),
            None,
        )
    }
    .map_err(|error| RendererError::Device(format!("create Vulkan target image: {error:?}")))?;
    let image_requirements =
        unsafe { device.get_image_memory_requirements(pending.resources.image) };
    let image_memory_type = find_memory_type(
        memory_properties,
        image_requirements.memory_type_bits,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    pending.resources.image_memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(image_requirements.size)
                .memory_type_index(image_memory_type),
            None,
        )
    }
    .map_err(|error| RendererError::Device(format!("allocate Vulkan target: {error:?}")))?;
    unsafe { device.bind_image_memory(pending.resources.image, pending.resources.image_memory, 0) }
        .map_err(|error| RendererError::Device(format!("bind Vulkan target: {error:?}")))?;
    pending.resources.image_view = unsafe {
        device.create_image_view(
            &vk::ImageViewCreateInfo::default()
                .image(pending.resources.image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(TARGET_FORMAT)
                .subresource_range(
                    vk::ImageSubresourceRange::default()
                        .aspect_mask(vk::ImageAspectFlags::COLOR)
                        .level_count(1)
                        .layer_count(1),
                ),
            None,
        )
    }
    .map_err(|error| RendererError::Device(format!("create Vulkan target view: {error:?}")))?;
    let readback_size = u64::from(width) * u64::from(height) * 4;
    pending.resources.readback = unsafe {
        device.create_buffer(
            &vk::BufferCreateInfo::default()
                .size(readback_size)
                .usage(vk::BufferUsageFlags::TRANSFER_DST)
                .sharing_mode(vk::SharingMode::EXCLUSIVE),
            None,
        )
    }
    .map_err(|error| RendererError::Device(format!("create Vulkan readback: {error:?}")))?;
    let readback_requirements =
        unsafe { device.get_buffer_memory_requirements(pending.resources.readback) };
    let readback_memory_type = find_memory_type(
        memory_properties,
        readback_requirements.memory_type_bits,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    pending.resources.readback_memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(readback_requirements.size)
                .memory_type_index(readback_memory_type),
            None,
        )
    }
    .map_err(|error| RendererError::Device(format!("allocate Vulkan readback: {error:?}")))?;
    unsafe {
        device.bind_buffer_memory(
            pending.resources.readback,
            pending.resources.readback_memory,
            0,
        )
    }
    .map_err(|error| RendererError::Device(format!("bind Vulkan readback: {error:?}")))?;
    pending.resources.command_pool = unsafe {
        device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
                .queue_family_index(queue_family_index),
            None,
        )
    }
    .map_err(|error| RendererError::Device(format!("create Vulkan command pool: {error:?}")))?;
    pending.resources.command_buffer = unsafe {
        device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(pending.resources.command_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| RendererError::Device(format!("allocate Vulkan command buffer: {error:?}")))?
    .into_iter()
    .next()
    .ok_or_else(|| RendererError::Device("allocate Vulkan command buffer returned none".into()))?;
    pending.resources.fence = unsafe {
        device.create_fence(
            &vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED),
            None,
        )
    }
    .map_err(|error| RendererError::Device(format!("create Vulkan fence: {error:?}")))?;
    Ok(pending.finish())
}

fn find_memory_type(
    properties: &vk::PhysicalDeviceMemoryProperties,
    allowed: u32,
    required: vk::MemoryPropertyFlags,
) -> Result<u32, RendererError> {
    (0..properties.memory_type_count)
        .find(|index| {
            allowed & (1 << index) != 0
                && properties.memory_types[*index as usize]
                    .property_flags
                    .contains(required)
        })
        .ok_or_else(|| RendererError::Device(format!("no Vulkan memory type for {required:?}")))
}

#[cfg(all(test, feature = "native-ore-vulkan-experimental"))]
mod gpu_canvas_frame_number_tests {
    use super::super::ore_texture_vulkan_decl::{TextureViewVulkan, TextureVulkan};
    use super::super::vkutil_decl::Texture2D;
    use super::*;

    #[test]
    #[ignore = "requires a configured Vulkan test host"]
    fn surface_transfer_preserves_premultiplied_channels_on_gpu() {
        use super::super::surface_transfer::SurfaceTransfer;
        let mut backend = VulkanProductBackend::new(2, 2).expect("Vulkan host");
        let device = backend.device.clone();
        let memory = unsafe {
            backend
                .instance
                .get_physical_device_memory_properties(backend.physical_device)
        };
        for (format, expected) in [
            (vk::Format::B8G8R8A8_UNORM, [51u8, 34, 17, 128]),
            (vk::Format::R8G8B8A8_UNORM, [17u8, 34, 51, 128]),
        ] {
            let mut destination = TargetResourcesGuard::new(&device);
            unsafe {
                destination.resources.image = device
                    .create_image(
                        &vk::ImageCreateInfo::default()
                            .image_type(vk::ImageType::TYPE_2D)
                            .format(format)
                            .extent(vk::Extent3D {
                                width: 2,
                                height: 2,
                                depth: 1,
                            })
                            .mip_levels(1)
                            .array_layers(1)
                            .samples(vk::SampleCountFlags::TYPE_1)
                            .tiling(vk::ImageTiling::OPTIMAL)
                            .usage(
                                vk::ImageUsageFlags::TRANSFER_DST
                                    | vk::ImageUsageFlags::TRANSFER_SRC,
                            ),
                        None,
                    )
                    .unwrap();
                let requirements =
                    device.get_image_memory_requirements(destination.resources.image);
                destination.resources.image_memory = device
                    .allocate_memory(
                        &vk::MemoryAllocateInfo::default()
                            .allocation_size(requirements.size)
                            .memory_type_index(
                                find_memory_type(
                                    &memory,
                                    requirements.memory_type_bits,
                                    vk::MemoryPropertyFlags::DEVICE_LOCAL,
                                )
                                .unwrap(),
                            ),
                        None,
                    )
                    .unwrap();
                device
                    .bind_image_memory(
                        destination.resources.image,
                        destination.resources.image_memory,
                        0,
                    )
                    .unwrap();
            }
            let frame = backend.begin_frame(0, RenderMode::Msaa).unwrap();
            let command = backend.flush_target(frame).unwrap();
            let range = vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .level_count(1)
                .layer_count(1);
            let source = backend.target_mut().accessTargetImage(
                command,
                ImageAccess {
                    pipelineStages: vk::PipelineStageFlags::TRANSFER,
                    accessMask: vk::AccessFlags::TRANSFER_WRITE,
                    layout: vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                },
                ImageAccessAction::preserveContents,
            );
            unsafe {
                device.cmd_clear_color_image(
                    command,
                    source,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &vk::ClearColorValue {
                        float32: [17.0 / 255.0, 34.0 / 255.0, 51.0 / 255.0, 128.0 / 255.0],
                    },
                    &[range],
                );
            }
            backend.target_mut().accessTargetImage(
                command,
                ImageAccess {
                    pipelineStages: vk::PipelineStageFlags::TRANSFER,
                    accessMask: vk::AccessFlags::TRANSFER_READ,
                    layout: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                },
                ImageAccessAction::preserveContents,
            );
            let features = |format| unsafe { backend.instance.get_physical_device_format_properties(
                backend.physical_device, format) }.optimal_tiling_features;
            let transfer = SurfaceTransfer::choose(
                TARGET_FORMAT,
                format,
                features(TARGET_FORMAT),
                features(format),
            )
            .unwrap();
            unsafe {
                transfer.record(
                    &device,
                    command,
                    source,
                    destination.resources.image,
                    vk::Extent2D {
                        width: 2,
                        height: 2,
                    },
                );
                // Readback is only the test oracle. Production releases this image
                // to PRESENT_SRC_KHR instead and never records this buffer copy.
                device.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[vk::ImageMemoryBarrier::default()
                        .image(destination.resources.image)
                        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .subresource_range(range)
                        .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                        .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(vk::AccessFlags::TRANSFER_READ)],
                );
                device.cmd_copy_image_to_buffer(
                    command,
                    destination.resources.image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    backend.resources.readback,
                    &[vk::BufferImageCopy::default()
                        .image_subresource(
                            vk::ImageSubresourceLayers::default()
                                .aspect_mask(vk::ImageAspectFlags::COLOR)
                                .layer_count(1),
                        )
                        .image_extent(vk::Extent3D {
                            width: 2,
                            height: 2,
                            depth: 1,
                        })],
                );
                device.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::HOST,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[vk::BufferMemoryBarrier::default()
                        .buffer(backend.resources.readback)
                        .size(vk::WHOLE_SIZE)
                        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(vk::AccessFlags::HOST_READ)],
                    &[],
                );
            }
            backend.finish_submission(command).unwrap();
            backend.active_frame = false;
            let pixels = unsafe {
                let pointer = device
                    .map_memory(
                        backend.resources.readback_memory,
                        0,
                        16,
                        vk::MemoryMapFlags::empty(),
                    )
                    .unwrap();
                let pixels = std::slice::from_raw_parts(pointer.cast::<u8>(), 16).to_vec();
                device.unmap_memory(backend.resources.readback_memory);
                pixels
            };
            assert_eq!(pixels, expected.repeat(4), "destination {format:?}");
            assert_eq!(backend.readback_count, 0);
        }
    }

    #[test]
    #[ignore = "requires a configured Vulkan test host"]
    fn surface_fence_poll_preserves_pending_ownership_until_gpu_completion() {
        use super::super::surface_swapchain::wait_pending_fence;
        let backend = VulkanProductBackend::new(2, 2).expect("configured Vulkan test host");
        let fence = backend.resources.fence;
        unsafe {
            backend
                .device
                .reset_fences(&[fence])
                .expect("reset test fence")
        };
        let mut pending = true;
        for _ in 0..3 {
            assert!(!wait_pending_fence(&backend.device, fence, &mut pending, 0).unwrap());
            assert!(pending, "timeout must retain pending ownership");
        }
        unsafe {
            backend
                .device
                .queue_submit(backend.queue, &[], fence)
                .expect("signal test fence")
        };
        assert!(wait_pending_fence(&backend.device, fence, &mut pending, u64::MAX).unwrap());
        assert!(!pending);
        // An already-retired fence is not polled or reset again.
        unsafe {
            backend
                .device
                .reset_fences(&[fence])
                .expect("reset completed fence")
        };
        assert!(wait_pending_fence(&backend.device, fence, &mut pending, 0).unwrap());
    }

    #[test]
    #[ignore = "requires a configured Vulkan test host"]
    fn gpu_only_finish_submits_without_readback_and_preserves_next_frame() {
        let mut backend = VulkanProductBackend::new(2, 2).expect("configured Vulkan test host");
        let frame = backend
            .begin_frame(0xff112233, RenderMode::Msaa)
            .expect("GPU frame");
        backend
            .finish_frame_without_readback(frame)
            .expect("submit GPU frame");
        assert_eq!(backend.readback_count, 0);
        assert!(!backend.active_frame);
        let frame = backend
            .begin_frame(0xff112233, RenderMode::Msaa)
            .expect("headless frame");
        let pixels = backend.finish_frame(frame).expect("read headless frame");
        assert_eq!(backend.readback_count, 1);
        assert_eq!(pixels, [17, 34, 51, 255].repeat(4));

        backend.fail_next_finish_for_test();
        let frame = backend
            .begin_frame(0xff445566, RenderMode::Msaa)
            .expect("failing GPU frame");
        assert!(backend.finish_frame_without_readback(frame).is_err());
        // ExactSourceFrameCore drops an unsuccessful frame and invokes this
        // cleanup; this backend-level probe must honor the same contract.
        backend.abort_frame();
        let frame = backend
            .begin_frame(0xff445566, RenderMode::Msaa)
            .expect("recovered frame");
        assert_eq!(
            backend.finish_frame(frame).expect("recovered readback"),
            [68, 85, 102, 255].repeat(4)
        );
    }

    #[test]
    fn gpu_canvas_uses_the_single_monotonic_host_frame_stream() {
        let mut frame_number = 2;

        assert_eq!(gpu_canvas_frame_numbers(&mut frame_number, false), (2, 3));
        assert_eq!(frame_number, 3);

        assert_eq!(gpu_canvas_frame_numbers(&mut frame_number, true), (2, 3));
        assert_eq!(frame_number, 3);

        assert_eq!(gpu_canvas_frame_numbers(&mut frame_number, false), (3, 4));
        assert_eq!(frame_number, 4);
    }

    #[test]
    fn reclamation_guard_blocks_during_standalone_ore_and_active_work() {
        assert!(can_reclaim_completed_resources(false, false, false, false));
        assert!(!can_reclaim_completed_resources(true, false, false, false));
        assert!(!can_reclaim_completed_resources(false, true, false, false));
        assert!(!can_reclaim_completed_resources(false, false, true, false));
        assert!(!can_reclaim_completed_resources(false, false, false, true));
    }

    #[test]
    fn standalone_canvas_flush_reserves_in_flight_serial_after_caught_up_reclaim() {
        use nux_ore_metal::gpu_resource::{
            GPUResource, GPUResourceManagerOwner, GpuResourcePayload, ResourceHandle,
        };
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        #[repr(C)]
        struct FramebufferProbe {
            base: GPUResource,
            dropped: Arc<AtomicBool>,
        }
        unsafe impl GpuResourcePayload for FramebufferProbe {
            fn gpu_resource(&self) -> &GPUResource {
                &self.base
            }
            fn gpu_resource_mut(&mut self) -> &mut GPUResource {
                &mut self.base
            }
        }
        impl Drop for FramebufferProbe {
            fn drop(&mut self) {
                self.dropped.store(true, Ordering::Relaxed);
            }
        }

        let owner = GPUResourceManagerOwner::new();
        let manager = owner.manager();
        let mut frame_number = 1;
        // Simulate teardown catching up `safeFrameNumber == currentFrameNumber == 1`.
        manager.advanceFrameNumber(frame_number, frame_number);

        // Next offscreen canvas flush reserves `(current = 2, safe = 1)` so
        // `current > safe` before `DrawPass::begin` creates and drops a temporary
        // framebuffer prior to `commitCommandBuffer`.
        let (current, safe) = standalone_canvas_frame_numbers(&mut frame_number, false);
        assert_eq!((current, safe), (2, 1));
        assert_eq!(frame_number, 2);
        manager.advanceFrameNumber(current, safe);

        let dropped = Arc::new(AtomicBool::new(false));
        let temp_fb = ResourceHandle::new(
            Some(manager.clone()),
            FramebufferProbe {
                base: nux_ore_metal::new_gpu_resource_backend_base(),
                dropped: Arc::clone(&dropped),
            },
        );
        drop(temp_fb);
        assert!(
            !dropped.load(Ordering::Relaxed),
            "temporary framebuffer must stay alive in purgatory until submission completes"
        );
        assert_eq!(manager.purgatory_len(), 1);

        // While a frame or standalone ORE command is already recording, reuse
        // the current serial without advancing `frame_number`.
        assert_eq!(
            standalone_canvas_frame_numbers(&mut frame_number, true),
            (2, 1)
        );
        assert_eq!(frame_number, 2);

        // Once GPU submission completes and teardown catches up, purgatory drains.
        manager.advanceFrameNumber(frame_number, frame_number);
        assert!(dropped.load(Ordering::Relaxed));
        assert_eq!(manager.purgatory_len(), 0);
        owner.shutdown();
    }

    #[test]
    #[ignore = "requires a configured Vulkan test host"]
    fn wrap_canvas_texture_uses_the_texture_backed_target_and_publishes_resources() {
        let mut backend = VulkanProductBackend::new(2, 2).expect("configured Vulkan test host");
        let canvas = unsafe { Pin::get_unchecked_mut(backend.context_pin()) }
            .makeRenderCanvasExecutable(2, 2);
        assert!(canvas.operator_bool());

        let canvas_ptr = canvas.get();
        let (expected_image, expected_view) = {
            let canvas = unsafe { &mut *canvas_ptr };
            let texture_ptr = unsafe { &mut *canvas.renderImage() }.getTexture();
            assert!(!texture_ptr.is_null());
            let texture = unsafe { &*texture_ptr.cast::<Texture2D>() };
            (texture.vkImage(), texture.vkImageView())
        };
        assert_ne!(expected_image, vk::Image::null());
        assert_ne!(expected_view, vk::ImageView::null());

        let ore_context = unsafe { Pin::get_unchecked_mut(backend.context_pin()) }.oreExecutable();
        let mut ore_context = NonNull::new(ore_context).expect("source-owned Vulkan ORE context");
        let context = match unsafe { ore_context.as_mut() } {
            OreContext::Vulkan(context) => &mut *context.borrow_mut(),
            #[allow(unreachable_patterns)]
            _ => panic!("exact Vulkan RenderContext returned a foreign ORE context"),
        };
        let expected_manager = nux_ore_metal::context_backend_manager(&*context)
            .expect("source-owned Vulkan resource manager");
        let expected_domain = nux_ore_metal::context_backend_domain(&*context);
        let wrapped = unsafe { context.wrapCanvasTexture(canvas_ptr.cast::<c_void>()) }
            .expect("production wrapCanvasTexture result");

        assert!(wrapped.belongsTo(&expected_domain));
        assert!(
            wrapped
                .manager()
                .is_some_and(|manager| manager.ptr_eq(&expected_manager))
        );
        {
            let view = wrapped
                .downcast_ref::<TextureViewVulkan>()
                .expect("Vulkan texture-view payload");
            assert_eq!(view.m_vkImageView, expected_view);
            assert!(view.m_vkDestroyImageView.is_none());
            assert!(view.m_vkRenderTarget.is_some());

            let retained_texture = view.texture();
            assert!(retained_texture.belongsTo(&expected_domain));
            assert!(
                retained_texture
                    .manager()
                    .is_some_and(|manager| manager.ptr_eq(&expected_manager))
            );
            assert_eq!(retained_texture.width(), Some(2));
            assert_eq!(retained_texture.height(), Some(2));
            assert_eq!(retained_texture.isRenderTarget(), Some(true));
            let texture = retained_texture
                .downcast_ref::<TextureVulkan>()
                .expect("Vulkan texture payload");
            assert_eq!(texture.m_vkImage, expected_image);
            assert!(texture.m_vmaAllocation.is_none());
            assert_eq!(texture.m_vkLayout.get(), vk::ImageLayout::UNDEFINED);
        }
        drop(wrapped);
        drop(canvas);
    }
}
