//! Complete mechanical implementation translation of
//! `renderer/src/vulkan/vulkan_context.cpp`.
//! Updated through upstream `3c38b80eb2f6437a34cdbdc9fb8f1f96da23ad32`.

#![allow(non_snake_case)]

use super::vkutil_decl::{
    self, Buffer, Framebuffer, Image, ImageAccess, ImageAccessAction, ImageView, Mappability,
    Texture2D,
};
use super::vkutil_impl::vk_abort;
use super::vulkan_context_decl::{VulkanContext, VulkanFeatures};
use crate::mechanical_port::source::include::rive::refcnt_hpp::{make_rcp, rcp};
use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::IAABB;
use ash::vk;
use ash::vk::Handle;
use nux_ore_metal::gpu_resource::{GPUResourceManager, ResourceHandle};
use nux_render_api::ColorInt;
use std::ffi::CStr;
use std::mem::{ManuallyDrop, transmute_copy};
use std::sync::Arc;
use vk_mem::{AllocatorCreateFlags, AllocatorCreateInfo};

unsafe fn loadInstanceCommand<T: Copy>(
    get_instance_proc_addr: vk::PFN_vkGetInstanceProcAddr,
    instance: vk::Instance,
    name: &CStr,
) -> Option<T> {
    let command = unsafe { get_instance_proc_addr(instance, name.as_ptr()) }?;
    assert_eq!(core::mem::size_of::<T>(), core::mem::size_of_val(&command));
    Some(unsafe { transmute_copy(&command) })
}

unsafe fn loadDeviceCommand<T: Copy>(
    get_device_proc_addr: vk::PFN_vkGetDeviceProcAddr,
    device: vk::Device,
    name: &CStr,
) -> Option<T> {
    let command = unsafe { get_device_proc_addr(device, name.as_ptr()) }?;
    assert_eq!(core::mem::size_of::<T>(), core::mem::size_of_val(&command));
    Some(unsafe { transmute_copy(&command) })
}

impl VulkanContext {
    /// # Safety
    /// Handles and loader must remain valid for the returned context's lifetime.
    pub(crate) unsafe fn make(
        instance: vk::Instance,
        physicalDevice: vk::PhysicalDevice,
        device: vk::Device,
        features: VulkanFeatures,
        get_instance_proc_addr: vk::PFN_vkGetInstanceProcAddr,
        enableDebugNames: bool,
    ) -> Option<Arc<Self>> {
        let allocator = unsafe {
            make_vma_allocator(
                instance,
                physicalDevice,
                device,
                features,
                get_instance_proc_addr,
            )
        }?;
        Some(unsafe {
            Self::new_with_allocator(
                instance,
                physicalDevice,
                device,
                features,
                get_instance_proc_addr,
                Some(allocator),
                enableDebugNames,
            )
        })
    }
    /// # Safety
    /// The raw handles and loader must be a compatible live Vulkan tuple and
    /// must remain valid through `shutdown` and final context release.
    pub(crate) unsafe fn new(
        instance: vk::Instance,
        physicalDevice: vk::PhysicalDevice,
        device: vk::Device,
        features: VulkanFeatures,
        get_instance_proc_addr: vk::PFN_vkGetInstanceProcAddr,
        enableDebugNames: bool,
    ) -> Arc<Self> {
        unsafe {
            Self::new_with_allocator(
                instance,
                physicalDevice,
                device,
                features,
                get_instance_proc_addr,
                None,
                enableDebugNames,
            )
        }
    }

    pub(crate) unsafe fn new_with_allocator(
        instance: vk::Instance,
        physicalDevice: vk::PhysicalDevice,
        device: vk::Device,
        features: VulkanFeatures,
        get_instance_proc_addr: vk::PFN_vkGetInstanceProcAddr,
        allocator: Option<vk_mem::Allocator>,
        enableDebugNames: bool,
    ) -> Arc<Self> {
        // The source GPUResourceManager base is constructed before every
        // Vulkan member and allocator initializer.
        let manager_owner = nux_ore_metal::gpu_resource::GPUResourceManagerOwner::new();
        let static_fn = ash::StaticFn {
            get_instance_proc_addr,
        };
        let ash_instance = unsafe { ash::Instance::load(&static_fn, instance) };
        let ash_device = unsafe { ash::Device::load(ash_instance.fp_v1_0(), device) };
        let GetDeviceProcAddr: Option<vk::PFN_vkGetDeviceProcAddr> = unsafe {
            loadInstanceCommand(get_instance_proc_addr, instance, c"vkGetDeviceProcAddr")
        };
        let get_device_proc_addr =
            GetDeviceProcAddr.expect("Vulkan instance must publish vkGetDeviceProcAddr");
        let GetPhysicalDeviceFormatProperties = unsafe {
            loadInstanceCommand(
                get_instance_proc_addr,
                instance,
                c"vkGetPhysicalDeviceFormatProperties",
            )
        };
        let GetPhysicalDeviceProperties = unsafe {
            loadInstanceCommand(
                get_instance_proc_addr,
                instance,
                c"vkGetPhysicalDeviceProperties",
            )
        };
        let GetPhysicalDeviceQueueFamilyProperties = unsafe {
            loadInstanceCommand(
                get_instance_proc_addr,
                instance,
                c"vkGetPhysicalDeviceQueueFamilyProperties",
            )
        };
        let GetPhysicalDeviceFeatures = unsafe {
            loadInstanceCommand(
                get_instance_proc_addr,
                instance,
                c"vkGetPhysicalDeviceFeatures",
            )
        };
        let SetDebugUtilsObjectNameEXT = if enableDebugNames {
            unsafe {
                loadInstanceCommand(
                    get_instance_proc_addr,
                    instance,
                    c"vkSetDebugUtilsObjectNameEXT",
                )
            }
        } else {
            None
        };
        let properties = unsafe { ash_instance.get_physical_device_properties(physicalDevice) };
        let mut features = features;
        if properties.vendor_id == super::vkutil_decl::Qualcomm
            || properties.vendor_id == super::vkutil_decl::Imagination
        {
            features.colorWriteEnable = false;
        }
        let allocator = allocator
            .or_else(|| unsafe {
                make_vma_allocator(
                    instance,
                    physicalDevice,
                    device,
                    features,
                    get_instance_proc_addr,
                )
            })
            .unwrap_or_else(|| std::process::abort());
        assert!(
            properties.api_version >= features.apiVersion,
            "Supplied API version should not be newer than the physical device"
        );
        let d24 = unsafe {
            ash_instance.get_physical_device_format_properties(
                physicalDevice,
                vk::Format::D24_UNORM_S8_UINT,
            )
        }
        .optimal_tiling_features
        .contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT);
        let d32 = unsafe {
            ash_instance.get_physical_device_format_properties(
                physicalDevice,
                vk::Format::D32_SFLOAT_S8_UINT,
            )
        }
        .optimal_tiling_features
        .contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT);
        assert!(d24 || d32, "No suitable depth format supported!");

        macro_rules! load_device_command {
            ($name:ident) => {{
                let name =
                    CStr::from_bytes_with_nul(concat!("vk", stringify!($name), "\0").as_bytes())
                        .expect("static Vulkan command name");
                unsafe { loadDeviceCommand(get_device_proc_addr, device, name) }
            }};
        }

        Arc::new(Self {
            m_managerOwner: manager_owner,
            instance,
            physicalDevice,
            device,
            features,
            GetDeviceProcAddr,
            GetPhysicalDeviceFormatProperties,
            GetPhysicalDeviceProperties,
            GetPhysicalDeviceQueueFamilyProperties,
            GetPhysicalDeviceFeatures,
            SetDebugUtilsObjectNameEXT,
            AllocateCommandBuffers: load_device_command!(AllocateCommandBuffers),
            AllocateDescriptorSets: load_device_command!(AllocateDescriptorSets),
            BeginCommandBuffer: load_device_command!(BeginCommandBuffer),
            CmdBeginRenderPass: load_device_command!(CmdBeginRenderPass),
            CmdBindDescriptorSets: load_device_command!(CmdBindDescriptorSets),
            CmdBindIndexBuffer: load_device_command!(CmdBindIndexBuffer),
            CmdBindPipeline: load_device_command!(CmdBindPipeline),
            CmdBindVertexBuffers: load_device_command!(CmdBindVertexBuffers),
            CmdBlitImage: load_device_command!(CmdBlitImage),
            CmdClearColorImage: load_device_command!(CmdClearColorImage),
            CmdCopyBufferToImage: load_device_command!(CmdCopyBufferToImage),
            CmdDraw: load_device_command!(CmdDraw),
            CmdDrawIndexed: load_device_command!(CmdDrawIndexed),
            CmdEndRenderPass: load_device_command!(CmdEndRenderPass),
            CmdFillBuffer: load_device_command!(CmdFillBuffer),
            CmdNextSubpass: load_device_command!(CmdNextSubpass),
            CmdPipelineBarrier: load_device_command!(CmdPipelineBarrier),
            CmdPushConstants: load_device_command!(CmdPushConstants),
            CmdResetQueryPool: load_device_command!(CmdResetQueryPool),
            CmdSetBlendConstants: load_device_command!(CmdSetBlendConstants),
            CmdSetColorWriteEnableEXT: load_device_command!(CmdSetColorWriteEnableEXT),
            CmdSetCullMode: load_device_command!(CmdSetCullMode),
            CmdSetDepthWriteEnable: load_device_command!(CmdSetDepthWriteEnable),
            CmdSetScissor: load_device_command!(CmdSetScissor),
            CmdSetStencilCompareMask: load_device_command!(CmdSetStencilCompareMask),
            CmdSetStencilOp: load_device_command!(CmdSetStencilOp),
            CmdSetStencilReference: load_device_command!(CmdSetStencilReference),
            CmdSetStencilWriteMask: load_device_command!(CmdSetStencilWriteMask),
            CmdSetViewport: load_device_command!(CmdSetViewport),
            CmdWriteTimestamp: load_device_command!(CmdWriteTimestamp),
            CreateCommandPool: load_device_command!(CreateCommandPool),
            CreateDescriptorPool: load_device_command!(CreateDescriptorPool),
            CreateDescriptorSetLayout: load_device_command!(CreateDescriptorSetLayout),
            CreateFramebuffer: load_device_command!(CreateFramebuffer),
            CreateFence: load_device_command!(CreateFence),
            CreateGraphicsPipelines: load_device_command!(CreateGraphicsPipelines),
            CreateImageView: load_device_command!(CreateImageView),
            CreatePipelineCache: load_device_command!(CreatePipelineCache),
            CreatePipelineLayout: load_device_command!(CreatePipelineLayout),
            CreateQueryPool: load_device_command!(CreateQueryPool),
            CreateRenderPass: load_device_command!(CreateRenderPass),
            CreateSampler: load_device_command!(CreateSampler),
            CreateShaderModule: load_device_command!(CreateShaderModule),
            DestroyCommandPool: load_device_command!(DestroyCommandPool),
            DestroyDescriptorPool: load_device_command!(DestroyDescriptorPool),
            DestroyDescriptorSetLayout: load_device_command!(DestroyDescriptorSetLayout),
            DestroyFence: load_device_command!(DestroyFence),
            DestroyFramebuffer: load_device_command!(DestroyFramebuffer),
            DestroyImageView: load_device_command!(DestroyImageView),
            DestroyPipeline: load_device_command!(DestroyPipeline),
            DestroyPipelineCache: load_device_command!(DestroyPipelineCache),
            DestroyPipelineLayout: load_device_command!(DestroyPipelineLayout),
            DestroyQueryPool: load_device_command!(DestroyQueryPool),
            DestroyRenderPass: load_device_command!(DestroyRenderPass),
            DestroySampler: load_device_command!(DestroySampler),
            DestroyShaderModule: load_device_command!(DestroyShaderModule),
            EndCommandBuffer: load_device_command!(EndCommandBuffer),
            FreeCommandBuffers: load_device_command!(FreeCommandBuffers),
            FreeDescriptorSets: load_device_command!(FreeDescriptorSets),
            GetPipelineCacheData: load_device_command!(GetPipelineCacheData),
            GetQueryPoolResults: load_device_command!(GetQueryPoolResults),
            MergePipelineCaches: load_device_command!(MergePipelineCaches),
            QueueSubmit: load_device_command!(QueueSubmit),
            QueueWaitIdle: load_device_command!(QueueWaitIdle),
            ResetCommandBuffer: load_device_command!(ResetCommandBuffer),
            ResetDescriptorPool: load_device_command!(ResetDescriptorPool),
            ResetFences: load_device_command!(ResetFences),
            UpdateDescriptorSets: load_device_command!(UpdateDescriptorSets),
            WaitForFences: load_device_command!(WaitForFences),
            m_ashInstance: ash_instance,
            m_ashDevice: ash_device,
            m_vmaAllocator: ManuallyDrop::new(allocator),
            physicalDeviceProperties: properties,
            m_pipelineCache: vk::PipelineCache::null(),
            m_pipelineCacheSeeded: false,
            m_supportsD24S8: d24,
            m_allocationFailureCount: std::sync::atomic::AtomicU32::new(0),
            m_abortsOnAllocationFailure: std::sync::atomic::AtomicBool::new(true),
        })
    }

    fn isPipelineCacheCompatible(&self, data: &[u8]) -> bool {
        if data.len() < std::mem::size_of::<vk::PipelineCacheHeaderVersionOne>() {
            return false;
        }
        // The byte slice need not be aligned. This Vulkan header contains only
        // integer fields and a UUID; the checked length covers the entire read.
        let header = unsafe {
            data.as_ptr()
                .cast::<vk::PipelineCacheHeaderVersionOne>()
                .read_unaligned()
        };
        header.header_size as usize >= std::mem::size_of_val(&header)
            && header.header_version == vk::PipelineCacheHeaderVersion::ONE
            && header.vendor_id == self.physicalDeviceProperties.vendor_id
            && header.device_id == self.physicalDeviceProperties.device_id
            && header.pipeline_cache_uuid == self.physicalDeviceProperties.pipeline_cache_uuid
    }

    fn createPipelineCache(&self, data: &[u8]) -> vk::PipelineCache {
        let info = vk::PipelineCacheCreateInfo::default().initial_data(data);
        let mut cache = vk::PipelineCache::null();
        let result = unsafe {
            self.CreatePipelineCache.expect("vkCreatePipelineCache")(
                self.device,
                &info,
                std::ptr::null(),
                &mut cache,
            )
        };
        if result != vk::Result::SUCCESS {
            vk::PipelineCache::null()
        } else {
            cache
        }
    }

    pub(crate) fn initPipelineCache(&mut self, data: &[u8]) {
        assert_eq!(self.m_pipelineCache, vk::PipelineCache::null());
        let data = if self.isPipelineCacheCompatible(data) {
            data
        } else {
            &[]
        };
        self.m_pipelineCache = self.createPipelineCache(data);
        self.m_pipelineCacheSeeded =
            self.m_pipelineCache != vk::PipelineCache::null() && !data.is_empty();
    }

    pub(crate) fn pipelineCacheDataSize(&self) -> usize {
        self.cacheDataSize(self.m_pipelineCache)
    }

    /// Status-preserving size query for C-API persistence exports: distinguishes
    /// an unavailable cache (`Ok(0)`) from a Vulkan driver error (`Err(result)`).
    pub(crate) fn tryPipelineCacheDataSize(&self) -> Result<usize, vk::Result> {
        if self.m_pipelineCache == vk::PipelineCache::null() {
            return Ok(0);
        }
        let mut size = 0;
        let result = unsafe {
            self.GetPipelineCacheData.expect("vkGetPipelineCacheData")(
                self.device,
                self.m_pipelineCache,
                &mut size,
                std::ptr::null_mut(),
            )
        };
        if result == vk::Result::SUCCESS {
            Ok(size)
        } else {
            Err(result)
        }
    }

    /// Status-preserving bounded read of the pipeline cache for C-API export.
    /// Returns `Ok(Ok(bytes))` when the full cache fits within `capacity`,
    /// `Ok(Err(required_len))` without allocating past `capacity` when the
    /// cache exceeds `capacity`, and `Err((last_size, result))` on a Vulkan
    /// driver failure or exhausted `VK_INCOMPLETE` retries while still within
    /// `capacity` (preserving the last successfully queried byte length).
    pub(crate) fn tryPipelineCacheDataUpTo(
        &self,
        capacity: usize,
    ) -> Result<Result<Vec<u8>, usize>, (usize, vk::Result)> {
        if self.m_pipelineCache == vk::PipelineCache::null() {
            return Ok(Ok(Vec::new()));
        }
        const MAX_ATTEMPTS: usize = 4;
        let mut last_size = 0usize;
        for _ in 0..MAX_ATTEMPTS {
            let mut size = self
                .tryPipelineCacheDataSize()
                .map_err(|result| (last_size, result))?;
            last_size = size;
            if size == 0 {
                return Ok(Ok(Vec::new()));
            }
            if size > capacity {
                return Ok(Err(size));
            }
            let mut data = vec![0u8; size];
            let result = unsafe {
                self.GetPipelineCacheData.expect("vkGetPipelineCacheData")(
                    self.device,
                    self.m_pipelineCache,
                    &mut size,
                    data.as_mut_ptr().cast(),
                )
            };
            if result == vk::Result::SUCCESS {
                data.truncate(size);
                return Ok(Ok(data));
            }
            if result == vk::Result::INCOMPLETE {
                continue;
            }
            return Err((last_size, result));
        }
        let final_size = self
            .tryPipelineCacheDataSize()
            .map_err(|result| (last_size, result))?;
        if final_size > capacity {
            Ok(Err(final_size))
        } else {
            Err((final_size, vk::Result::INCOMPLETE))
        }
    }

    fn cacheDataSize(&self, cache: vk::PipelineCache) -> usize {
        let mut size = 0;
        if cache == vk::PipelineCache::null()
            || unsafe {
                self.GetPipelineCacheData.expect("vkGetPipelineCacheData")(
                    self.device,
                    cache,
                    &mut size,
                    std::ptr::null_mut(),
                )
            } != vk::Result::SUCCESS
        {
            return 0;
        }
        size
    }

    fn cacheData(&self, cache: vk::PipelineCache) -> Vec<u8> {
        let mut size = self.cacheDataSize(cache);
        if size == 0 {
            return Vec::new();
        }
        let mut data = vec![0; size];
        // VK_INCOMPLETE still returns valid cache bytes when the cache grew
        // between the size query and read. Preserve that result as upstream does.
        let result = unsafe {
            self.GetPipelineCacheData.expect("vkGetPipelineCacheData")(
                self.device,
                cache,
                &mut size,
                data.as_mut_ptr().cast(),
            )
        };
        if result.as_raw() < 0 {
            return Vec::new();
        }
        data.resize(size, 0);
        data
    }

    pub(crate) fn pipelineCacheData(&self, merge_with: &[u8]) -> Vec<u8> {
        if self.m_pipelineCache == vk::PipelineCache::null()
            || !self.isPipelineCacheCompatible(merge_with)
        {
            return self.cacheData(self.m_pipelineCache);
        }
        let mut data = Vec::new();
        let merged = self.createPipelineCache(merge_with);
        if merged != vk::PipelineCache::null()
            && unsafe {
                self.MergePipelineCaches.expect("vkMergePipelineCaches")(
                    self.device,
                    merged,
                    1,
                    &self.m_pipelineCache,
                )
            } == vk::Result::SUCCESS
        {
            data = self.cacheData(merged);
        }
        unsafe {
            self.DestroyPipelineCache.expect("vkDestroyPipelineCache")(
                self.device,
                merged,
                std::ptr::null(),
            );
        }
        data
    }

    pub(crate) fn shutdown(&self) {
        self.m_managerOwner.shutdown();
    }

    pub(crate) fn advanceFrameNumber(&self, current: u64, safe: u64) {
        self.manager().advanceFrameNumber(current, safe);
    }

    pub(crate) fn currentFrameNumber(&self) -> u64 {
        self.manager().currentFrameNumber()
    }

    pub(crate) fn safeFrameNumber(&self) -> u64 {
        self.manager().safeFrameNumber()
    }

    pub(crate) fn isFormatSupportedWithFeatureFlags(
        &self,
        format: vk::Format,
        flags: vk::FormatFeatureFlags,
    ) -> bool {
        unsafe {
            self.m_ashInstance
                .get_physical_device_format_properties(self.physicalDevice, format)
        }
        .optimal_tiling_features
        .contains(flags)
    }

    pub(crate) fn makeBuffer(
        self: &Arc<Self>,
        info: vk::BufferCreateInfo<'_>,
        mappability: Mappability,
    ) -> ResourceHandle<Buffer> {
        let payload = Buffer::new(Arc::clone(self), info, mappability);
        ResourceHandle::new(Some(self.manager()), payload)
    }

    pub(crate) fn makeImage(
        self: &Arc<Self>,
        info: vk::ImageCreateInfo<'_>,
        name: Option<&CStr>,
    ) -> ResourceHandle<Image> {
        let payload = Image::new(Arc::clone(self), info, name);
        ResourceHandle::new(Some(self.manager()), payload)
    }

    pub(crate) fn makeExternalImage(
        self: &Arc<Self>,
        image: vk::Image,
        info: vk::ImageCreateInfo<'_>,
        name: Option<&CStr>,
    ) -> ResourceHandle<Image> {
        let payload = Image::new_external(Arc::clone(self), image, info, name);
        ResourceHandle::new(Some(self.manager()), payload)
    }

    pub(crate) fn makeFramebuffer(
        self: &Arc<Self>,
        info: vk::FramebufferCreateInfo<'_>,
    ) -> ResourceHandle<Framebuffer> {
        let payload = Framebuffer::new(Arc::clone(self), info);
        ResourceHandle::new(Some(self.manager()), payload)
    }

    pub(crate) fn makeImageView(
        self: &Arc<Self>,
        image: ResourceHandle<Image>,
        name: Option<&CStr>,
    ) -> ResourceHandle<ImageView> {
        let image_info = image.info();
        let info = vk::ImageViewCreateInfo::default()
            .view_type(image_view_type_for_image_type(image_info.image_type))
            .format(image_info.format)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: image_aspect_flags_for_format(image_info.format),
                level_count: image_info.mip_levels,
                layer_count: 1,
                ..Default::default()
            });
        self.makeImageViewWithInfo(image, info, name)
    }

    pub(crate) fn makeImageViewWithInfo(
        self: &Arc<Self>,
        image: ResourceHandle<Image>,
        info: vk::ImageViewCreateInfo<'_>,
        name: Option<&CStr>,
    ) -> ResourceHandle<ImageView> {
        let payload = ImageView::new(Arc::clone(self), Some(image), info, name);
        ResourceHandle::new(Some(self.manager()), payload)
    }

    pub(crate) fn makeExternalImageView(
        self: &Arc<Self>,
        info: vk::ImageViewCreateInfo<'_>,
        name: Option<&CStr>,
    ) -> ResourceHandle<ImageView> {
        let payload = ImageView::new(Arc::clone(self), None, info, name);
        ResourceHandle::new(Some(self.manager()), payload)
    }

    pub(crate) fn makeTexture2D(
        self: &Arc<Self>,
        info: vk::ImageCreateInfo<'_>,
        name: Option<&CStr>,
    ) -> rcp<Texture2D> {
        make_rcp(|| Texture2D::new(Arc::clone(self), info, name))
    }

    pub(crate) fn makeTexture2DFromImage(
        self: &Arc<Self>,
        image: ResourceHandle<Image>,
        name: Option<&CStr>,
    ) -> rcp<Texture2D> {
        make_rcp(|| Texture2D::new_from_image(Arc::clone(self), image, name))
    }

    pub(crate) fn updateImageDescriptorSets(
        &self,
        set: vk::DescriptorSet,
        mut write: vk::WriteDescriptorSet<'_>,
        infos: &[vk::DescriptorImageInfo],
    ) {
        write.s_type = vk::StructureType::WRITE_DESCRIPTOR_SET;
        write.dst_set = set;
        write.descriptor_count = u32::try_from(infos.len()).unwrap();
        write.p_image_info = infos.as_ptr();
        unsafe { self.m_ashDevice.update_descriptor_sets(&[write], &[]) };
    }

    pub(crate) fn updateBufferDescriptorSets(
        &self,
        set: vk::DescriptorSet,
        mut write: vk::WriteDescriptorSet<'_>,
        infos: &[vk::DescriptorBufferInfo],
    ) {
        write.s_type = vk::StructureType::WRITE_DESCRIPTOR_SET;
        write.dst_set = set;
        write.descriptor_count = u32::try_from(infos.len()).unwrap();
        write.p_buffer_info = infos.as_ptr();
        unsafe { self.m_ashDevice.update_descriptor_sets(&[write], &[]) };
    }

    pub(crate) fn memoryBarrier(
        &self,
        command: vk::CommandBuffer,
        src: vk::PipelineStageFlags,
        dst: vk::PipelineStageFlags,
        dependency: vk::DependencyFlags,
        mut barrier: vk::MemoryBarrier<'_>,
    ) {
        barrier.s_type = vk::StructureType::MEMORY_BARRIER;
        unsafe {
            self.m_ashDevice.cmd_pipeline_barrier(
                command,
                src,
                dst,
                dependency,
                &[barrier],
                &[],
                &[],
            )
        };
    }

    pub(crate) fn imageMemoryBarriers(
        &self,
        command: vk::CommandBuffer,
        src: vk::PipelineStageFlags,
        dst: vk::PipelineStageFlags,
        dependency: vk::DependencyFlags,
        barriers: &mut [vk::ImageMemoryBarrier<'_>],
    ) {
        for barrier in barriers.iter_mut() {
            barrier.s_type = vk::StructureType::IMAGE_MEMORY_BARRIER;
            if barrier.subresource_range.aspect_mask.is_empty() {
                barrier.subresource_range.aspect_mask = vk::ImageAspectFlags::COLOR;
            }
            if barrier.subresource_range.level_count == 0 {
                barrier.subresource_range.level_count = vk::REMAINING_MIP_LEVELS;
            }
            if barrier.subresource_range.layer_count == 0 {
                barrier.subresource_range.layer_count = vk::REMAINING_ARRAY_LAYERS;
            }
        }
        unsafe {
            self.m_ashDevice
                .cmd_pipeline_barrier(command, src, dst, dependency, &[], &[], barriers)
        };
    }

    pub(crate) fn imageMemoryBarrier(
        &self,
        command: vk::CommandBuffer,
        src: vk::PipelineStageFlags,
        dst: vk::PipelineStageFlags,
        dependency: vk::DependencyFlags,
        mut barrier: vk::ImageMemoryBarrier<'_>,
    ) {
        self.imageMemoryBarriers(
            command,
            src,
            dst,
            dependency,
            core::slice::from_mut(&mut barrier),
        );
    }

    pub(crate) fn simpleImageMemoryBarrier(
        &self,
        command: vk::CommandBuffer,
        src: ImageAccess,
        dst: ImageAccess,
        image: vk::Image,
        action: ImageAccessAction,
        dependency: vk::DependencyFlags,
    ) -> ImageAccess {
        assert_ne!(image, vk::Image::null());
        if src != dst {
            self.imageMemoryBarrier(
                command,
                src.pipelineStages,
                dst.pipelineStages,
                dependency,
                vk::ImageMemoryBarrier::default()
                    .src_access_mask(src.accessMask)
                    .dst_access_mask(dst.accessMask)
                    .old_layout(if action == ImageAccessAction::preserveContents {
                        src.layout
                    } else {
                        vk::ImageLayout::UNDEFINED
                    })
                    .new_layout(dst.layout)
                    .image(image),
            );
        }
        dst
    }

    pub(crate) fn bufferMemoryBarrier(
        &self,
        command: vk::CommandBuffer,
        src: vk::PipelineStageFlags,
        dst: vk::PipelineStageFlags,
        dependency: vk::DependencyFlags,
        mut barrier: vk::BufferMemoryBarrier<'_>,
    ) {
        barrier.s_type = vk::StructureType::BUFFER_MEMORY_BARRIER;
        if barrier.size == 0 {
            barrier.size = vk::WHOLE_SIZE;
        }
        unsafe {
            self.m_ashDevice.cmd_pipeline_barrier(
                command,
                src,
                dst,
                dependency,
                &[],
                &[barrier],
                &[],
            )
        };
    }

    pub(crate) fn clearColorImage(
        &self,
        command: vk::CommandBuffer,
        color: ColorInt,
        image: vk::Image,
        layout: vk::ImageLayout,
    ) {
        let value = vkutil_decl::color_clear_rgba32f(color);
        let range = vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            level_count: 1,
            layer_count: 1,
            ..Default::default()
        };
        unsafe {
            self.m_ashDevice
                .cmd_clear_color_image(command, image, layout, &value, &[range])
        };
    }

    pub(crate) fn blitSubRect(
        &self,
        command: vk::CommandBuffer,
        src: vk::Image,
        src_layout: vk::ImageLayout,
        dst: vk::Image,
        dst_layout: vk::ImageLayout,
        bounds: &IAABB,
    ) {
        if bounds.empty() {
            return;
        }
        let sub = vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            layer_count: 1,
            ..Default::default()
        };
        let blit = vk::ImageBlit {
            src_subresource: sub,
            src_offsets: [
                vk::Offset3D {
                    x: bounds.left,
                    y: bounds.top,
                    z: 0,
                },
                vk::Offset3D {
                    x: bounds.right,
                    y: bounds.bottom,
                    z: 1,
                },
            ],
            dst_subresource: sub,
            dst_offsets: [
                vk::Offset3D {
                    x: bounds.left,
                    y: bounds.top,
                    z: 0,
                },
                vk::Offset3D {
                    x: bounds.right,
                    y: bounds.bottom,
                    z: 1,
                },
            ],
        };
        unsafe {
            self.m_ashDevice.cmd_blit_image(
                command,
                src,
                src_layout,
                dst,
                dst_layout,
                &[blit],
                vk::Filter::NEAREST,
            )
        };
    }

    pub(crate) fn setDebugNameIfEnabled<T: Handle>(
        &self,
        handle: T,
        object_type: vk::ObjectType,
        name: Option<&CStr>,
    ) {
        let handle = handle.as_raw();
        if handle == 0 {
            return;
        }
        let (Some(function), Some(name)) = (self.SetDebugUtilsObjectNameEXT, name) else {
            return;
        };
        let info = vk::DebugUtilsObjectNameInfoEXT {
            object_type,
            object_handle: handle,
            p_object_name: name.as_ptr(),
            ..Default::default()
        };
        let _ = unsafe { function(self.device, &info) };
    }
}

unsafe fn make_vma_allocator(
    instance: vk::Instance,
    physicalDevice: vk::PhysicalDevice,
    device: vk::Device,
    features: VulkanFeatures,
    get_instance_proc_addr: vk::PFN_vkGetInstanceProcAddr,
) -> Option<vk_mem::Allocator> {
    let ash_instance = unsafe {
        ash::Instance::load(
            &ash::StaticFn {
                get_instance_proc_addr,
            },
            instance,
        )
    };
    let ash_device = unsafe { ash::Device::load(ash_instance.fp_v1_0(), device) };
    let mut info = AllocatorCreateInfo::new(&ash_instance, &ash_device, physicalDevice);
    info.flags = AllocatorCreateFlags::EXTERNALLY_SYNCHRONIZED;
    info.vulkan_api_version = features.apiVersion;
    match unsafe { vk_mem::Allocator::new(info) } {
        Ok(allocator) => Some(allocator),
        Err(error) => {
            super::vkutil_impl::vkReportAllocationError(
                error,
                "the VMA allocator",
                file!(),
                line!(),
            );
            None
        }
    }
}

fn image_view_type_for_image_type(image_type: vk::ImageType) -> vk::ImageViewType {
    match image_type {
        vk::ImageType::TYPE_2D => vk::ImageViewType::TYPE_2D,
        _ => panic!("unsupported Vulkan image type {image_type:?}"),
    }
}
fn image_aspect_flags_for_format(format: vk::Format) -> vk::ImageAspectFlags {
    match format {
        vk::Format::D24_UNORM_S8_UINT | vk::Format::D32_SFLOAT_S8_UINT => {
            vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL
        }
        _ => vk::ImageAspectFlags::COLOR,
    }
}

impl Drop for VulkanContext {
    fn drop(&mut self) {
        if self.m_pipelineCache != vk::PipelineCache::null() {
            unsafe {
                self.DestroyPipelineCache.expect("vkDestroyPipelineCache")(
                    self.device,
                    self.m_pipelineCache,
                    std::ptr::null(),
                );
            }
        }
        unsafe { ManuallyDrop::drop(&mut self.m_vmaAllocator) };
    }
}
