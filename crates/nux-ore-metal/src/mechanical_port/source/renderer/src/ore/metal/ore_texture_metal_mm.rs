/*
 * Copyright 2025 Rive
 */

// #include "ore_texture_metal.hpp"
// #include "rive/rive_types.hpp"

// #import <Metal/Metal.h>

// Mechanical translation of the complete pinned source implementation
// renderer/src/ore/metal/ore_texture_metal.mm.
// Upstream source revision: 4ac7b32798da0482e441ef09304dc3b480ed3ee5

#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(non_upper_case_globals)]
#![cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use super::*;

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use core::ffi::c_void;
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use std::ptr::NonNull;

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use objc2::runtime::ProtocolObject;
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use objc2_metal::{
    MTLBlitCommandEncoder, MTLBuffer, MTLCommandBuffer, MTLCommandEncoder, MTLDevice, MTLOrigin,
    MTLRegion, MTLResource, MTLResourceOptions, MTLSize, MTLStorageMode, MTLTexture,
};

use crate::mechanical_port::source::renderer::include::rive::renderer::ore::ore_context_metal_hpp::{
    UncommittedTextureHazard, is_command_buffer_committed,
};

// namespace rive::ore

impl TextureMetal {
    pub fn upload(&self, data: &TextureDataDesc<'_>) -> Result<(), TextureUploadError> {
        <Self as TextureApi>::upload(self, data)
    }

    // void TextureMetal::uploadImpl(const TextureDataDesc& data)
    pub fn uploadImpl(&self, data: &TextureDataDesc<'_>) -> Result<(), TextureUploadError> {
        debug_assert!(self.m_mtlTexture.is_some());
        debug_assert!(data.data.is_some());

        let texture = self
            .m_mtlTexture
            .as_ref()
            .ok_or(TextureUploadError::MissingNativeTexture)?;
        if self.base.isTransient()
            || texture.storageMode() == objc2_metal::MTLStorageMode::Memoryless
        {
            return Err(TextureUploadError::Validation(
                "upload: transient/memoryless textures cannot be uploaded".into(),
            ));
        }
        let bytes = data.data.ok_or(TextureUploadError::NullData)?;
        if bytes.is_empty() {
            return Err(TextureUploadError::EmptyData);
        }

        let region = MTLRegion {
            origin: MTLOrigin {
                x: data.x as usize,
                y: data.y as usize,
                z: data.z as usize,
            },
            size: MTLSize {
                width: data.width as usize,
                height: data.height as usize,
                depth: data.depth as usize,
            },
        };

        // Apple's `replaceRegion:` docs require `bytesPerImage = 0` for
        // non-array 2D textures (Metal API Validation aborts on any other
        // value). For texture3D / array2D the value is the per-slice stride.
        let row_bytes = data.bytesPerRow as usize;
        let mtlBytesPerImage: usize = if self.base.r#type() == TextureType::texture3D
            || self.base.r#type() == TextureType::array2D
        {
            row_bytes
                .checked_mul(data.rowsPerImage as usize)
                .ok_or(TextureUploadError::SizeOverflow)?
        } else {
            0
        };

        // C++ receives only a raw pointer, but Metal reads the complete region
        // synchronously. Validate the borrowed Rust span before crossing that
        // unsafe native boundary so it cannot authorize an out-of-provenance
        // read.
        let required = match self.base.r#type() {
            TextureType::texture3D => mtlBytesPerImage
                .checked_mul(data.depth as usize)
                .ok_or(TextureUploadError::SizeOverflow)?,
            TextureType::array2D => mtlBytesPerImage,
            TextureType::texture2D | TextureType::cube => row_bytes
                .checked_mul(data.height as usize)
                .ok_or(TextureUploadError::SizeOverflow)?,
        };
        if bytes.len() < required {
            return Err(TextureUploadError::DataTooShort {
                required,
                actual: bytes.len(),
            });
        }

        // Check for an uncommitted intra-CB ordering hazard FIRST. When an
        // active or suspended ORE command buffer (or an uncommitted shared Rive
        // command buffer) requires GPU-ordered serialization, encoding a
        // staging blit onto that same queue-ordered command buffer guarantees
        // ordering against both earlier passes on this CB AND all earlier
        // committed CBs on the same MTLCommandQueue — without stalling the
        // CPU in `waitForInFlightReads()` waiting for unrelated prior frames.
        match self.checkUncommittedRecordingHazard() {
            UncommittedTextureHazard::None => {
                // Synchronize against committed in-flight frames (including
                // committed shared Rive CBs for Rive-adopted textures) before
                // performing a CPU-immediate `replaceRegion` write.
                self.waitForInFlightReads();
                let bytes = NonNull::new(bytes.as_ptr().cast_mut().cast::<c_void>())
                    .ok_or(TextureUploadError::NullData)?;
                unsafe {
                    texture.replaceRegion_mipmapLevel_slice_withBytes_bytesPerRow_bytesPerImage(
                        region,
                        data.mipLevel as usize,
                        data.layer as usize,
                        bytes,
                        data.bytesPerRow as usize,
                        mtlBytesPerImage,
                    );
                }
                Ok(())
            }
            UncommittedTextureHazard::ActiveRenderPass => Err(TextureUploadError::Validation(
                "upload: cannot upload to an in-use texture while a Metal render pass is active on the same command buffer".into(),
            )),
            UncommittedTextureHazard::ActiveCommandBuffer {
                command_buffer,
                external_rive_cb,
            } => self.uploadViaBlitEncoder(
                &command_buffer,
                texture,
                bytes,
                required,
                region,
                data.mipLevel as usize,
                data.layer as usize,
                row_bytes,
                if self.base.r#type() == TextureType::texture3D {
                    mtlBytesPerImage
                } else {
                    0
                },
                external_rive_cb,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn uploadViaBlitEncoder(
        &self,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        texture: &ProtocolObject<dyn MTLTexture>,
        bytes: &[u8],
        required: usize,
        region: MTLRegion,
        destination_level: usize,
        destination_slice: usize,
        source_bytes_per_row: usize,
        source_bytes_per_image: usize,
        external_rive_cb: bool,
    ) -> Result<(), TextureUploadError> {
        if !command_buffer.retainedReferences() {
            return Err(TextureUploadError::Validation(
                "upload: cannot encode staging blit onto an unretained Metal command buffer".into(),
            ));
        }
        if required == 0
            || region.size.width == 0
            || region.size.height == 0
            || region.size.depth == 0
        {
            return Err(TextureUploadError::Validation(
                "upload: empty region cannot be uploaded during active command buffer".into(),
            ));
        }
        if texture.sampleCount() > 1 {
            return Err(TextureUploadError::Validation(
                "upload: multisampled texture upload during active command buffer is unsupported"
                    .into(),
            ));
        }
        if self.base.r#type() != TextureType::texture3D && region.size.depth != 1 {
            return Err(TextureUploadError::Validation(
                "upload: non-3D texture blit upload requires region depth == 1".into(),
            ));
        }
        if is_command_buffer_committed(command_buffer.status()) {
            return Err(TextureUploadError::Validation(
                "upload: active command buffer is already committed for blit upload".into(),
            ));
        }
        if matches!(
            self.format(),
            TextureFormat::depth16unorm
                | TextureFormat::depth24plusStencil8
                | TextureFormat::depth32float
                | TextureFormat::depth32floatStencil8
        ) {
            return Err(TextureUploadError::Validation(
                "upload: depth/stencil texture upload during active command buffer is unsupported"
                    .into(),
            ));
        }
        let device = texture.device();
        let staging = device
            .newBufferWithLength_options(required, MTLResourceOptions::StorageModeShared)
            .ok_or_else(|| {
                TextureUploadError::Validation(
                    "upload: failed to allocate Metal staging buffer for intra-CB texture upload"
                        .into(),
                )
            })?;
        unsafe {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                staging.contents().as_ptr().cast::<u8>(),
                required,
            );
        }
        let encoder = command_buffer.blitCommandEncoder().ok_or_else(|| {
            TextureUploadError::Validation(
                "upload: failed to create Metal blit encoder for intra-CB texture upload".into(),
            )
        })?;
        unsafe {
            encoder
                .copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                    &staging,
                    0,
                    source_bytes_per_row,
                    source_bytes_per_image,
                    region.size,
                    texture,
                    destination_slice,
                    destination_level,
                    region.origin,
                );
        }
        #[cfg(target_os = "macos")]
        if texture.storageMode() == MTLStorageMode::Managed {
            encoder.synchronizeResource(ProtocolObject::from_ref(texture));
        }
        encoder.endEncoding();
        self.markBound();
        if external_rive_cb {
            self.markBlitUploadedOnExternalRiveCb();
        }
        Ok(())
    }
}

impl TextureApi for TextureMetal {
    fn width(&self) -> u32 {
        self.base.width()
    }

    fn height(&self) -> u32 {
        self.base.height()
    }

    fn depthOrArrayLayers(&self) -> u32 {
        self.base.depthOrArrayLayers()
    }

    fn format(&self) -> TextureFormat {
        self.base.format()
    }

    fn r#type(&self) -> TextureType {
        self.base.r#type()
    }

    fn numMipmaps(&self) -> u32 {
        self.base.numMipmaps()
    }

    fn sampleCount(&self) -> u32 {
        self.base.sampleCount()
    }

    fn isRenderTarget(&self) -> bool {
        self.base.isRenderTarget()
    }

    fn isTransient(&self) -> bool {
        self.base.isTransient()
    }

    fn uploadImpl(&self, data: &TextureDataDesc<'_>) -> Result<(), TextureUploadError> {
        TextureMetal::uploadImpl(self, data)
    }
}

// } // namespace rive::ore
