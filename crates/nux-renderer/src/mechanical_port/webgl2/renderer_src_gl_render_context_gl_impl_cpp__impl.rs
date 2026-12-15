//! Complete mechanical implementation translation of
//! `renderer/src/gl/render_context_gl_impl.cpp` for the frozen
//! `RIVE_WEBGL + RIVE_CANVAS + WITH_RIVE_TOOLS` profile.

#![allow(non_snake_case, non_upper_case_globals)]

use super::gl_state_decl::{GLState, ScissorAction};
use super::gl_utils_decl::{self as glutils, Buffer, Framebuffer, Program, Shader, Texture as GLTexture, VAO};
use super::gles3_decl::*;
use super::render_buffer_gl_impl_decl::RenderBufferGLImpl;
use super::render_context_gl_decl::*;
use super::render_target_gl_decl::{
    FramebufferRenderTargetGL, MSAAResolveAction, RenderTargetGL, RenderTargetGLApi,
    TextureRenderTargetGL, FRAMEBUFFER_RENDER_TARGET_GL_LITE_RTTI_TYPE_ID,
    TEXTURE_RENDER_TARGET_GL_LITE_RTTI_TYPE_ID,
};
use crate::mechanical_port::source::include::rive::gpu_texture_format_hpp::GPUTextureFormat;
use crate::mechanical_port::source::include::rive::refcnt_hpp::{make_rcp, rcp, static_rcp_cast, RefCntTarget};
use crate::mechanical_port::source::include::rive::renderer_hpp::{
    RenderBuffer, RenderBufferFlags, RenderBufferType, RenderPathContract, RendererContract,
};
use crate::mechanical_port::source::include::utils::lite_rtti_hpp::{
    LiteRttiBase, LiteRttiTypeId,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::buffer_ring_hpp::{
    BufferRing, BufferRingContract,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp as gpu;
use crate::mechanical_port::source::renderer::include::rive::renderer::range_chunker_hpp::{
    DSIndexRangeChunker, RangeChunker,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::render_canvas_hpp::RenderCanvas;
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_helper_impl_hpp::{
    RenderContextHelperBackendContract, RenderContextHelperBufferFactoryContract,
    RenderContextHelperImpl, RenderContextHelperImplAccess,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::{
    FlushResources, FrameDescriptor, RenderContext, RenderContextContract,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_renderer_hpp::RiveRenderer;
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_paint_hpp::RiveRenderPaint;
use crate::mechanical_port::source::renderer::src::rive_render_path_hpp::RiveRenderPath;
use crate::mechanical_port::source::renderer::src::gpu_cpp::{
    StorageTextureBufferSize, StorageTextureSize,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_impl_hpp::RenderContextImpl;
use crate::mechanical_port::source::renderer::include::rive::renderer::render_target_hpp::RenderTarget;
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_image_hpp::RiveRenderImage;
use crate::mechanical_port::source::renderer::include::rive::renderer::texture_hpp::Texture as RiveTexture;
use core::ffi::c_void;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::mem::ManuallyDrop;
use std::rc::Rc;

pub(crate) const PINNED_SOURCE: &str =
    include_str!("source/renderer_src_gl_render_context_gl_impl.cpp");
const _: [(); 134743] = [(); PINNED_SOURCE.len()];

// Exact host-side bindings from shaders/constants.glsl.
const FLUSH_UNIFORM_BUFFER_IDX: GLuint = 0;
const PATH_BUFFER_IDX: GLuint = 2;

const PAINT_AUX_BUFFER_IDX: GLuint = 3;
const CONTOUR_BUFFER_IDX: GLuint = 4;
const TESS_VERTEX_TEXTURE_IDX: GLuint = 6;
const GRAD_TEXTURE_IDX: GLuint = 7;
const GAUSSIAN_INTEGRAL_TEXTURE_IDX: GLuint = 8;
const FEATHER_ATLAS_TEXTURE_IDX: GLuint = 9;
const IMAGE_TEXTURE_IDX: GLuint = 10;
const DST_COLOR_TEXTURE_IDX: GLuint = 11;
const DEFAULT_BINDINGS_SET_SIZE: GLuint = 12;
const COLOR_PLANE_IDX: usize = 0;
const CLIP_PLANE_IDX: usize = 1;
const COVERAGE_PLANE_IDX: usize = 3;
const IMAGE_FIRST_ATTRIB_IDX: GLuint = 2;
const IMAGE_RECT_LAST_ATTRIB_IDX: GLuint = gpu::ImageRectInstance::LastAttribIdx as GLuint;
const IMAGE_MESH_LAST_ATTRIB_IDX: GLuint = gpu::ImageMeshInstance::LastAttribIdx as GLuint;

// Exact export substitutions emitted by the frozen shader minifier.
const GLSL_ATLAS_FEATHERED_FILL: &str = "PC";
const GLSL_ATLAS_FEATHERED_STROKE: &str = "TC";
const GLSL_ATLAS_RENDER_TARGET_R32I_ATOMIC_TEXTURE: &str = "FE";
const GLSL_ATLAS_RENDER_TARGET_R32UI_FRAMEBUFFER_FETCH: &str = "DE";
const GLSL_ATLAS_RENDER_TARGET_R32UI_PLS_ANGLE: &str =
    "EXPORTED_ATLAS_RENDER_TARGET_R32UI_PLS_ANGLE";
const GLSL_ATLAS_RENDER_TARGET_R8_PLS_EXT: &str = "EE";
const GLSL_ATLAS_RENDER_TARGET_RGBA8_UNORM: &str = "GF";
const GLSL_BORROWED_COVERAGE_PASS: &str = "FC";
const GLSL_CLEAR_COVERAGE: &str = "LE";
const GLSL_CLOCKWISE_FILL: &str = "ME";
const GLSL_COALESCED_PLS_RESOLVE_AND_TRANSFER: &str = "HD";
const GLSL_DISABLE_SHADER_STORAGE_BUFFERS: &str = "WF";
const GLSL_DRAW_IMAGE: &str = "SE";
const GLSL_DRAW_IMAGE_MESH: &str = "OB";
const GLSL_DRAW_IMAGE_RECT: &str = "ED";
const GLSL_DRAW_INTERIOR_TRIANGLES: &str = "DB";
const GLSL_DRAW_PATH: &str = "SD";
const GLSL_DRAW_RENDER_TARGET_UPDATE_BOUNDS: &str = "NF";
const GLSL_ENABLE_FEATHER: &str = "IB";
const GLSL_ENABLE_INSTANCE_INDEX: &str = "HE";
const GLSL_DS_POLAR_STROKE: &str = "AD";
const GLSL_DS_HAIRLINE_STROKE: &str = "BD";
const GLSL_ENABLE_BASE_VERTEX: &str = "ND";
const GLSL_DRAW_DEPTHSTENCIL_PATH: &str =
    include_str!("source/generated_glsl_embedded/draw_depthstencil_path.minified.glsl");
const GLSL_ENABLE_KHR_BLEND: &str = "RE";
const GLSL_FEATHER_ATLAS_BLIT: &str = "FB";
const GLSL_FIXED_FUNCTION_COLOR_OUTPUT: &str = "Q";
const GLSL_ENABLE_RENDER_TARGET_BOTTOM_UP: &str = "VD";
const GLSL_OPTIONALLY_FLAT: &str = "NB";
const GLSL_RENDER_MODE_DEPTH_STENCIL: &str = "CB";
const GLSL_RESOLVE_PLS: &str = "WC";
const GLSL_USING_PLS_STORAGE_TEXTURES: &str = "XF";
const GLSL_FlushUniforms: &str = "RB";
const GLSL_atlasRenderTexture: &str = "JF";
const GLSL_contourBuffer: &str = "CD";
const GLSL_dstColorTexture: &str = "LD";
const GLSL_featherAtlasTexture: &str = "ID";
const GLSL_gaussianIntegralTexture: &str = "ZC";
const GLSL_gradTexture: &str = "YC";
const GLSL_imageTexture: &str = "SB";
const GLSL_paintAuxBuffer: &str = "KB";
const GLSL_pathBuffer: &str = "JB";
const GLSL_sourceTexture: &str = "JC";
const GLSL_tessVertexTexture: &str = "WB";

const GLSL_GLSL: &str = include_str!("source/generated_glsl_embedded/glsl.minified.glsl");
const GLSL_CONSTANTS: &str = include_str!("source/generated_glsl_embedded/constants.minified.glsl");
const GLSL_FLUSH_UNIFORMS: &str =
    include_str!("source/generated_glsl_embedded/flush_uniforms.minified.glsl");
const GLSL_COMMON: &str = include_str!("source/generated_glsl_embedded/common.minified.glsl");
const GLSL_COLOR_RAMP: &str =
    include_str!("source/generated_glsl_embedded/color_ramp.minified.glsl");
const GLSL_BEZIER_UTILS: &str =
    include_str!("source/generated_glsl_embedded/bezier_utils.minified.glsl");
const GLSL_TESSELLATE: &str =
    include_str!("source/generated_glsl_embedded/tessellate.minified.glsl");
const GLSL_RENDER_ATLAS: &str =
    include_str!("source/generated_glsl_embedded/render_atlas.minified.glsl");
const GLSL_ADVANCED_BLEND: &str =
    include_str!("source/generated_glsl_embedded/advanced_blend.minified.glsl");
const GLSL_DRAW_PATH_COMMON: &str =
    include_str!("source/generated_glsl_embedded/draw_path_common.minified.glsl");
const GLSL_GRADIENT_PACKING_COMMON: &str =
    include_str!("source/generated_glsl_embedded/gradient_packing_common.minified.glsl");
const GLSL_DRAW_PATH_VERT: &str =
    include_str!("source/generated_glsl_embedded/draw_path.minified.vert");
const GLSL_DRAW_RASTER_ORDER_PATH_FRAG: &str =
    include_str!("source/generated_glsl_embedded/draw_raster_order_path.minified.frag");
const GLSL_DRAW_CLOCKWISE_PATH_FRAG: &str =
    include_str!("source/generated_glsl_embedded/draw_clockwise_path.minified.frag");
const GLSL_DRAW_CLOCKWISE_CLIP_FRAG: &str =
    include_str!("source/generated_glsl_embedded/draw_clockwise_clip.minified.frag");
const GLSL_DRAW_IMAGE_MESH_VERT: &str =
    include_str!("source/generated_glsl_embedded/draw_image_mesh.minified.vert");
const GLSL_DRAW_MESH_FRAG: &str =
    include_str!("source/generated_glsl_embedded/draw_mesh.minified.frag");
const GLSL_RESOLVE_ATLAS: &str =
    include_str!("source/generated_glsl_embedded/resolve_atlas.minified.glsl");
const GLSL_BLIT_TEXTURE_AS_DRAW: &str =
    include_str!("source/generated_glsl_embedded/blit_texture_as_draw.minified.glsl");
const GLSL_STENCIL_DRAW: &str =
    include_str!("source/generated_glsl_embedded/stencil_draw.minified.glsl");
const GLSL_DRAW_DEPTHSTENCIL_MESH_FRAG: &str =
    include_str!("source/generated_glsl_embedded/draw_depthstencil_mesh.minified.frag");

fn isTessellationDraw(drawType: gpu::DrawType) -> bool {
    matches!(
        drawType,
        gpu::DrawType::midpointFanPatches
            | gpu::DrawType::midpointFanCenterAAPatches
            | gpu::DrawType::outerCurvePatches
            | gpu::DrawType::depthStrokes
            | gpu::DrawType::depthAAStrokes
            | gpu::DrawType::depthAAOuterHairline
            | gpu::DrawType::stencilMidpointFanBorrowedCoverage
            | gpu::DrawType::stencilDynamicMidpointFans
            | gpu::DrawType::stencilDynamicOuterCubics
            | gpu::DrawType::stencilMidpointFans
            | gpu::DrawType::stencilMidpointFanReset
            | gpu::DrawType::stencilMidpointFanWinding
            | gpu::DrawType::stencilMidpointFanCover
            | gpu::DrawType::stencilOuterCubicBorrowedCoverage
            | gpu::DrawType::stencilOuterCubicReset
            | gpu::DrawType::stencilOuterCubicWinding
            | gpu::DrawType::stencilOuterCubicCover
            | gpu::DrawType::stencilOuterCubics
    )
}

fn selectFeatherAtlasRenderType(
    capabilities: &GLCapabilities,
    desired: FeatherAtlasRenderType,
) -> FeatherAtlasRenderType {
    if desired <= FeatherAtlasRenderType::r16f && capabilities.EXT_color_buffer_half_float() {
        return FeatherAtlasRenderType::r16f;
    }
    if desired <= FeatherAtlasRenderType::r32f
        && capabilities.EXT_color_buffer_float()
        && capabilities.EXT_float_blend()
    {
        return FeatherAtlasRenderType::r32f;
    }
    if desired <= FeatherAtlasRenderType::r32uiFramebufferFetch
        && capabilities.EXT_shader_framebuffer_fetch()
    {
        return FeatherAtlasRenderType::r32uiFramebufferFetch;
    }
    // RIVE_WEBGL admits ANGLE PLS, never native EXT PLS or image atomics.
    if desired <= FeatherAtlasRenderType::r32uiPixelLocalStorageANGLE
        && capabilities.ANGLE_shader_pixel_local_storage_coherent()
    {
        return FeatherAtlasRenderType::r32uiPixelLocalStorageANGLE;
    }
    FeatherAtlasRenderType::rgba8
}

fn needsFeatherAtlasResolveDraw(renderType: FeatherAtlasRenderType) -> bool {
    !matches!(
        renderType,
        FeatherAtlasRenderType::r16f | FeatherAtlasRenderType::r32f
    )
}

unsafe fn textureGLNativeHandle(base: *const RiveTexture) -> *mut c_void {
    let texture = unsafe { &*base.cast::<TextureGLImpl>() };
    let execution = (&*texture.rust_execution).clone();
    execution.withCurrent(|| texture.m_texture.id() as usize as *mut c_void)
}

impl TextureGLImpl {
    pub(crate) fn new(
        width: u32,
        height: u32,
        textureID: GLuint,
        execution: GLExecutionStamp,
    ) -> Self {
        let mut base = RiveTexture::new(width, height);
        base.destroy_complete = |base| unsafe { drop(Box::from_raw(base.cast::<TextureGLImpl>())) };
        base.setNativeHandleDispatch(textureGLNativeHandle);
        base.install_owner_thread_execution(
            execution.domain().ownerThreadFinalReleaseRoute(),
            execution.domain().key(),
            execution.generation(),
        );
        Self {
            base: ManuallyDrop::new(base),
            m_texture: ManuallyDrop::new(GLTexture::AdoptInExecution(textureID, execution.clone())),
            rust_execution: ManuallyDrop::new(execution),
        }
    }
}

unsafe impl RefCntTarget for TextureGLImpl {
    fn r#ref(&self) {
        self.base.r#ref();
    }
    unsafe fn unref(&self) {
        unsafe { self.base.unref() }
    }
    unsafe fn onRefCntReachedZero(ptr: *const Self) {
        unsafe { drop(Box::from_raw(ptr.cast_mut())) }
    }
}

impl Drop for TextureGLImpl {
    fn drop(&mut self) {
        unsafe {
            ManuallyDrop::drop(&mut self.m_texture);
            ManuallyDrop::drop(&mut self.base);
            ManuallyDrop::drop(&mut self.rust_execution);
        }
    }
}

impl BufferRingGLImpl {
    fn new(
        target: GLenum,
        capacityInBytes: usize,
        state: GLStateOwner,
        execution: GLExecutionStamp,
    ) -> Self {
        let mut owner = Self {
            base: ManuallyDrop::new(BufferRing::new(capacityInBytes)),
            m_target: target,
            m_bufferID: 0,
            m_state: ManuallyDrop::new(state),
            rust_execution: ManuallyDrop::new(execution.clone()),
        };
        execution.withCurrent(|| {
            owner.m_bufferID = generateGLObject(GLObjectKind::Buffer);
            owner
                .m_state
                .borrow_mut()
                .bindBuffer(target, owner.m_bufferID);
            recordGLCommand(GLCommand::BufferData {
                target,
                size: capacityInBytes,
                data: None,
                usage: GL_DYNAMIC_DRAW,
            });
        });
        owner
    }

    fn bufferID(&self) -> GLuint {
        self.m_bufferID
    }
}

impl BufferRingContract for BufferRingGLImpl {
    fn bufferRing(&self) -> &BufferRing {
        &self.base
    }
    fn bufferRingMut(&mut self) -> &mut BufferRing {
        &mut self.base
    }
    fn onMapBuffer(&mut self, _bufferIdx: i32, _mapSizeInBytes: usize) -> *mut c_void {
        let execution = (&*self.rust_execution).clone();
        execution.withCurrent(|| self.base.shadowBuffer().cast())
    }
    fn onUnmapAndSubmitBuffer(&mut self, _bufferIdx: i32, mapSizeInBytes: usize) {
        let data = unsafe {
            std::slice::from_raw_parts(self.base.shadowBuffer(), mapSizeInBytes).to_vec()
        };
        let execution = (&*self.rust_execution).clone();
        execution.withCurrent(|| {
            self.m_state
                .borrow_mut()
                .bindBuffer(self.m_target, self.m_bufferID);
            recordGLCommand(GLCommand::BufferSubData {
                target: self.m_target,
                offset: 0,
                data,
            });
        });
    }
}

impl Drop for BufferRingGLImpl {
    fn drop(&mut self) {
        let execution = (&*self.rust_execution).clone();
        let _ =
            execution.withDeleteCurrent(|| self.m_state.borrow_mut().deleteBuffer(self.m_bufferID));
        unsafe {
            ManuallyDrop::drop(&mut self.m_state);
            ManuallyDrop::drop(&mut self.base);
            ManuallyDrop::drop(&mut self.rust_execution);
        }
    }
}

impl StorageBufferRingGLImpl {
    fn new(
        capacityInBytes: usize,
        structure: gpu::StorageBufferStructure,
        state: GLStateOwner,
        execution: GLExecutionStamp,
    ) -> Self {
        Self {
            base: ManuallyDrop::new(BufferRingGLImpl::new(
                GL_SHADER_STORAGE_BUFFER,
                capacityInBytes,
                state,
                execution,
            )),
            m_bufferStructure: structure,
        }
    }

    fn bindToRenderContext(&self, bindingIdx: GLuint, bindingSize: usize, offset: usize) {
        let execution = (&*self.base.rust_execution).clone();
        execution.withCurrent(|| {
            recordGLCommand(GLCommand::BindBufferRange {
                target: GL_SHADER_STORAGE_BUFFER,
                index: bindingIdx,
                buffer: self.base.bufferID(),
                offset: u32::try_from(offset).expect("storage offset fits WebGL"),
                size: u32::try_from(bindingSize).expect("storage binding fits WebGL"),
            });
        });
    }
}

impl BufferRingContract for StorageBufferRingGLImpl {
    fn bufferRing(&self) -> &BufferRing {
        &self.base.base
    }
    fn bufferRingMut(&mut self) -> &mut BufferRing {
        &mut self.base.base
    }
    fn onMapBuffer(&mut self, bufferIdx: i32, mapSizeInBytes: usize) -> *mut c_void {
        self.base.onMapBuffer(bufferIdx, mapSizeInBytes)
    }
    fn onUnmapAndSubmitBuffer(&mut self, bufferIdx: i32, mapSizeInBytes: usize) {
        self.base.onUnmapAndSubmitBuffer(bufferIdx, mapSizeInBytes)
    }
}

impl Drop for StorageBufferRingGLImpl {
    fn drop(&mut self) {
        unsafe { ManuallyDrop::drop(&mut self.base) }
    }
}

fn storageTextureInternalFormat(structure: gpu::StorageBufferStructure) -> GLenum {
    match structure {
        gpu::StorageBufferStructure::uint32x4 => GL_RGBA32UI,
        gpu::StorageBufferStructure::uint32x2 => GL_RG32UI,
        gpu::StorageBufferStructure::float32x4 => GL_RGBA32F,
    }
}

fn storageTextureFormat(structure: gpu::StorageBufferStructure) -> GLenum {
    match structure {
        gpu::StorageBufferStructure::uint32x4 => GL_RGBA_INTEGER,
        gpu::StorageBufferStructure::uint32x2 => GL_RG_INTEGER,
        gpu::StorageBufferStructure::float32x4 => GL_RGBA,
    }
}

fn storageTextureType(structure: gpu::StorageBufferStructure) -> GLenum {
    match structure {
        gpu::StorageBufferStructure::uint32x4 | gpu::StorageBufferStructure::uint32x2 => {
            GL_UNSIGNED_INT
        }
        gpu::StorageBufferStructure::float32x4 => GL_FLOAT,
    }
}

impl TexelBufferRingWebGL {
    pub(crate) fn new(
        capacityInBytes: usize,
        structure: gpu::StorageBufferStructure,
        state: GLStateOwner,
        execution: GLExecutionStamp,
    ) -> Self {
        let storageCapacity = StorageTextureBufferSize(capacityInBytes, structure);
        execution.withCurrent(|| {
            let mut owner = Self {
                base: ManuallyDrop::new(BufferRing::new(storageCapacity)),
                m_bufferStructure: structure,
                m_state: ManuallyDrop::new(state),
                m_width: 0,
                m_height: 0,
                // C++ default-constructs every Texture before the constructor
                // body clears those names to establish lazy storage slots.
                m_textures: ManuallyDrop::new(std::array::from_fn(|_| GLTexture::new())),
                rust_execution: ManuallyDrop::new(execution.clone()),
            };
            (owner.m_width, owner.m_height) = StorageTextureSize(capacityInBytes, structure);
            for texture in owner.m_textures.iter_mut() {
                texture.moveAssign(GLTexture::Zero());
            }
            owner
        })
    }

    pub(crate) fn bindToRenderContext(
        &mut self,
        bindingIdx: GLuint,
        bindingSize: usize,
        offset: usize,
        slot: usize,
        reallocateTexture: bool,
    ) {
        assert!(
            slot == 0
                || self
                    .m_state
                    .borrow()
                    .capabilities()
                    .avoidTexSubImage2DOnInFlightTextures
        );
        assert!(
            !reallocateTexture
                || self
                    .m_state
                    .borrow()
                    .capabilities()
                    .avoidTexSubImage2DOnInFlightTextures
        );
        assert!(slot < gpu::kBufferRingSize as usize);
        let (width, height) = StorageTextureSize(bindingSize, self.m_bufferStructure);
        let uploadSize = width as usize
            * height as usize
            * gpu::StorageBufferElementSizeInBytes(self.m_bufferStructure) as usize;
        assert!(offset + uploadSize <= self.base.capacityInBytes());
        let bytes = unsafe {
            std::slice::from_raw_parts(self.base.shadowBuffer().add(offset), uploadSize).to_vec()
        };
        let execution = (&*self.rust_execution).clone();
        execution.withCurrent(|| {
            recordGLCommand(GLCommand::ActiveTexture(GL_TEXTURE0 + bindingIdx));
            if self.m_textures[slot].id() == 0 || reallocateTexture {
                self.m_textures[slot].moveAssign(GLTexture::new());
                recordGLCommand(GLCommand::BindTexture(
                    GL_TEXTURE_2D,
                    self.m_textures[slot].id(),
                ));
                recordGLCommand(GLCommand::TexStorage2D {
                    target: GL_TEXTURE_2D,
                    levels: 1,
                    internal_format: storageTextureInternalFormat(self.m_bufferStructure),
                    width: self.m_width,
                    height: self.m_height,
                });
                glutils::SetTexture2DSamplingParams(
                    GL_NEAREST,
                    GL_NEAREST,
                    GL_CLAMP_TO_EDGE as GLint,
                    GL_CLAMP_TO_EDGE as GLint,
                );
            } else {
                recordGLCommand(GLCommand::BindTexture(
                    GL_TEXTURE_2D,
                    self.m_textures[slot].id(),
                ));
            }
            recordGLCommand(GLCommand::TexSubImage2D {
                target: GL_TEXTURE_2D,
                level: 0,
                x: 0,
                y: 0,
                width,
                height,
                format: storageTextureFormat(self.m_bufferStructure),
                type_: storageTextureType(self.m_bufferStructure),
                data: bytes,
            });
        });
    }
}

impl BufferRingContract for TexelBufferRingWebGL {
    fn bufferRing(&self) -> &BufferRing {
        &self.base
    }
    fn bufferRingMut(&mut self) -> &mut BufferRing {
        &mut self.base
    }
    fn onMapBuffer(&mut self, _bufferIdx: i32, _mapSizeInBytes: usize) -> *mut c_void {
        let execution = (&*self.rust_execution).clone();
        execution.withCurrent(|| self.base.shadowBuffer().cast())
    }
    fn onUnmapAndSubmitBuffer(&mut self, _bufferIdx: i32, _mapSizeInBytes: usize) {}
}

impl Drop for TexelBufferRingWebGL {
    fn drop(&mut self) {
        let execution = (&*self.rust_execution).clone();
        if execution
            .withDeleteCurrent(|| {
                // C++ destroys array elements in reverse order. Enter the owning
                // domain so dropping a replaced ring retires its names immediately.
                for texture in self.m_textures.iter_mut().rev() {
                    unsafe { std::ptr::drop_in_place(texture) };
                }
            })
            .is_none()
        {
            for texture in self.m_textures.iter_mut().rev() {
                // A lost generation has no live GL names to delete. Release
                // the old stamp without queuing names in a foreign domain.
                drop(texture.0.takeObject());
                unsafe { std::ptr::drop_in_place(texture) };
            }
        }
        unsafe {
            ManuallyDrop::drop(&mut self.m_state);
            ManuallyDrop::drop(&mut self.base);
            ManuallyDrop::drop(&mut self.rust_execution);
        }
    }
}

fn bytesOfSlice<T: Copy>(values: &[T]) -> Vec<u8> {
    unsafe {
        std::slice::from_raw_parts(values.as_ptr().cast::<u8>(), std::mem::size_of_val(values))
            .to_vec()
    }
}

fn bindUniformBlock(execution: &GLExecutionStamp, program: GLuint) {
    let block = execution
        .domain()
        .uniformBlockIndex(program, GLSL_FlushUniforms.as_bytes());
    recordGLCommand(GLCommand::UniformBlockBinding {
        program,
        block_index: block,
        binding: FLUSH_UNIFORM_BUFFER_IDX,
    });
}

fn newContextOwner(
    rendererString: Vec<u8>,
    capabilities: GLCapabilities,
    plsImpl: Option<Box<dyn PixelLocalStorageImpl>>,
    mode: ShaderCompilationMode,
    executionDomain: GLExecutionDomain,
) -> Box<RenderContextGLImpl> {
    let execution = executionDomain.stamp();
    let state = Rc::new(RefCell::new(GLState::newInDomain(
        capabilities,
        executionDomain,
    )));
    let mut owner = Box::new(RenderContextGLImpl {
        base: ManuallyDrop::new(RenderContextHelperImpl::new(RenderContextImpl::default())),
        m_capabilities: capabilities,
        m_plsImpl: ManuallyDrop::new(plsImpl),
        m_colorRampProgram: ManuallyDrop::new(Program::new()),
        m_colorRampVAO: ManuallyDrop::new(VAO::new()),
        m_colorRampFBO: ManuallyDrop::new(Framebuffer::new()),
        m_gradientTexture: 0,
        m_gaussianIntegralTexture: ManuallyDrop::new(GLTexture::new()),
        m_tessellateProgram: ManuallyDrop::new(Program::new()),
        m_tessellateVAO: ManuallyDrop::new(VAO::new()),
        m_tessSpanIndexBuffer: ManuallyDrop::new(Buffer::new()),
        m_tessellateFBO: ManuallyDrop::new(Framebuffer::new()),
        m_tessVertexTexture: 0,
        m_featherAtlasRenderType: selectFeatherAtlasRenderType(
            &capabilities,
            FeatherAtlasRenderType::r16f,
        ),
        m_featherAtlasVertexShader: ManuallyDrop::new(Shader::default()),
        m_featherAtlasFillProgram: ManuallyDrop::new(FeatherAtlasProgram::default()),
        m_featherAtlasStrokeProgram: ManuallyDrop::new(FeatherAtlasProgram::default()),
        m_featherAtlasFillPipelineState: gpu::FEATHER_ATLAS_FILL_PIPELINE_STATE,
        m_featherAtlasStrokePipelineState: gpu::FEATHER_ATLAS_STROKE_PIPELINE_STATE,
        m_featherAtlasResolveVertexShader: ManuallyDrop::new(Shader::default()),
        m_featherAtlasClearProgram: ManuallyDrop::new(Program::Zero()),
        m_featherAtlasResolveProgram: ManuallyDrop::new(Program::Zero()),
        m_featherAtlasResolveVAO: ManuallyDrop::new(VAO::new()),
        m_featherAtlasRenderTexture: ManuallyDrop::new(GLTexture::Zero()),
        m_featherAtlasTexture: ManuallyDrop::new(GLTexture::Zero()),
        m_featherAtlasRenderFBO: ManuallyDrop::new(Framebuffer::Zero()),
        m_featherAtlasResolveFBO: ManuallyDrop::new(Framebuffer::Zero()),
        m_pipelineManager: ManuallyDrop::new(GLPipelineManager {
            base: ManuallyDrop::new(AsyncPipelineManagerGLState::new(mode)),
            m_context: std::ptr::null_mut(),
        }),
        m_drawVAO: ManuallyDrop::new(VAO::new()),
        m_patchVerticesBuffer: ManuallyDrop::new(Buffer::new()),
        m_patchIndicesBuffer: ManuallyDrop::new(Buffer::new()),
        m_trianglesVAO: ManuallyDrop::new(VAO::new()),
        m_imageRectVAO: ManuallyDrop::new(VAO::new()),
        m_imageRectVertexBuffer: ManuallyDrop::new(Buffer::new()),
        m_imageRectIndexBuffer: ManuallyDrop::new(Buffer::new()),
        m_imageMeshVAO: ManuallyDrop::new(VAO::new()),
        m_emptyVAO: ManuallyDrop::new(VAO::new()),
        m_blitAsDrawProgram: ManuallyDrop::new(Program::Zero()),
        m_polyfillBufferTextureFences: ManuallyDrop::new(std::array::from_fn(|_| {
            glutils::Fence::default()
        })),
        m_polyfillBufferTextureIdx: 0,
        m_state: ManuallyDrop::new(state),
        m_testForAdvancedBlendError: false,
        rust_execution: ManuallyDrop::new(execution.clone()),
        rust_source_renderer_string: ManuallyDrop::new(rendererString),
    });
    owner.m_pipelineManager.m_context = &mut *owner;
    initializeContext(&mut owner);
    owner
}

#[cfg(test)]
pub(crate) fn newComponent097TestContextOwner(
    capabilities: GLCapabilities,
    executionDomain: GLExecutionDomain,
) -> Box<RenderContextGLImpl> {
    newContextOwner(
        b"WebGL component097 test renderer\0".to_vec(),
        capabilities,
        None,
        ShaderCompilationMode::standard,
        executionDomain,
    )
}

#[cfg(test)]
pub(crate) fn newComponent097SelectedContextOwner(
    options: ContextOptions,
    executionDomain: GLExecutionDomain,
) -> Option<Box<RenderContextGLImpl>> {
    executionDomain.withCurrent(|| {
        makeContextOwnerInCurrent(
            options,
            executionDomain.clone(),
            Some(&super::pls_impl_webgl_impl::PLS_IMPL_WEBGL_FACTORY),
        )
    })
}

fn initializeContext(context: &mut RenderContextGLImpl) {
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        let renderer = String::from_utf8_lossy(&context.rust_source_renderer_string);
        if context.m_capabilities.isANGLESystemDriver()
            && context.m_capabilities.KHR_blend_equation_advanced()
        {
            context.m_testForAdvancedBlendError = true;
        }

        if let Some(pls) = context.m_plsImpl.as_mut() {
            pls.getSupportedInterlockModes(
                &context.m_capabilities,
                &mut context.base.base.m_platformFeatures,
            );
        }
        let features = &mut context.base.base.m_platformFeatures;
        if context.m_capabilities.KHR_blend_equation_advanced()
            || context
                .m_capabilities
                .KHR_blend_equation_advanced_coherent()
        {
            features.supportsBlendAdvancedKHR = true;
        }
        if context
            .m_capabilities
            .KHR_blend_equation_advanced_coherent()
        {
            features.supportsBlendAdvancedCoherentKHR = true;
        }
        if context.m_capabilities.EXT_clip_cull_distance() {
            features.supportsClipPlanes = true;
        }
        if renderer.contains("Apple") && renderer.contains("Metal") {
            features.avoidFlatVaryings = true;
        }
        if context.m_capabilities.isPowerVR() || renderer.contains("Mali-G52") {
            features.alwaysFeatherToAtlas = true;
        }
        features.clipSpaceBottomUp = true;
        features.framebufferBottomUp = true;
        // GL state is dynamic, so combined subpasses share a single program.
        features.supportsPipelineDynamicState = true;
        // GLState implements ZERO/SRC_ALPHA blending and real color write masks.
        features.supportsDepthStencilLayerMask = true;
        features.maxTextureSize = u32::try_from(execution.domain().getInteger(GL_MAX_TEXTURE_SIZE))
            .expect("GL_MAX_TEXTURE_SIZE is nonnegative");
        features.supportsClipScissor = !(context.m_capabilities.isAdreno()
            && (600..700).contains(&context.m_capabilities.adrenoSeries)
            || context.m_capabilities.isANGLESystemDriver());
        features.supportsTextureCompressionBC =
            context.m_capabilities.EXT_texture_compression_s3tc()
                && context.m_capabilities.EXT_texture_compression_bptc();
        features.supportsTextureCompressionASTC =
            context.m_capabilities.KHR_texture_compression_astc_ldr();
        features.supportsTextureCompressionETC2 = context.m_capabilities.supportsETC2();

        let mut generalDefines = Vec::new();
        if !context.m_capabilities.ARB_shader_storage_buffer_object() {
            generalDefines.push(GLSL_DISABLE_SHADER_STORAGE_BUFFERS);
        }
        let colorRampSources = [
            GLSL_CONSTANTS,
            GLSL_FLUSH_UNIFORMS,
            GLSL_COMMON,
            GLSL_COLOR_RAMP,
        ];
        context.m_colorRampProgram.compileAndAttachShaderParts(
            GL_VERTEX_SHADER,
            &generalDefines,
            &colorRampSources,
            &context.m_capabilities,
        );
        context.m_colorRampProgram.compileAndAttachShaderParts(
            GL_FRAGMENT_SHADER,
            &generalDefines,
            &colorRampSources,
            &context.m_capabilities,
        );
        context.m_colorRampProgram.link();
        bindUniformBlock(&execution, context.m_colorRampProgram.id());

        context
            .m_state
            .borrow_mut()
            .bindVAO(context.m_colorRampVAO.id());
        recordGLCommand(GLCommand::EnableVertexAttribArray(0));
        recordGLCommand(GLCommand::VertexAttribDivisor(0, 1));

        recordGLCommand(GLCommand::ActiveTexture(
            GL_TEXTURE0 + GAUSSIAN_INTEGRAL_TEXTURE_IDX,
        ));
        recordGLCommand(GLCommand::BindTexture(
            GL_TEXTURE_2D,
            context.m_gaussianIntegralTexture.id(),
        ));
        recordGLCommand(GLCommand::TexStorage2D {
            target: GL_TEXTURE_2D,
            levels: 1,
            internal_format: GL_R16F,
            width: gpu::GAUSSIAN_TABLE_SIZE,
            height: 2,
        });
        context
            .m_state
            .borrow_mut()
            .bindBuffer(GL_PIXEL_UNPACK_BUFFER, 0);
        let gaussian = unsafe { &gpu::g_gaussianIntegralTableF16 };
        let inverse = unsafe { &gpu::g_inverseGaussianIntegralTableF16 };
        for (y, table) in [(0, gaussian), (1, inverse)] {
            recordGLCommand(GLCommand::TexSubImage2D {
                target: GL_TEXTURE_2D,
                level: 0,
                x: 0,
                y,
                width: gpu::GAUSSIAN_TABLE_SIZE,
                height: 1,
                format: GL_RED,
                type_: GL_HALF_FLOAT,
                data: bytesOfSlice(table),
            });
        }
        let filter = if context.m_capabilities.OES_texture_half_float_linear() {
            GL_LINEAR
        } else {
            GL_NEAREST
        };
        glutils::SetTexture2DSamplingParams(
            filter,
            filter,
            GL_CLAMP_TO_EDGE as GLint,
            GL_CLAMP_TO_EDGE as GLint,
        );

        let tessellateSources = [
            GLSL_CONSTANTS,
            GLSL_FLUSH_UNIFORMS,
            GLSL_COMMON,
            GLSL_BEZIER_UTILS,
            GLSL_TESSELLATE,
        ];
        context.m_tessellateProgram.compileAndAttachShaderParts(
            GL_VERTEX_SHADER,
            &generalDefines,
            &tessellateSources,
            &context.m_capabilities,
        );
        context.m_tessellateProgram.compileAndAttachShaderParts(
            GL_FRAGMENT_SHADER,
            &generalDefines,
            &tessellateSources,
            &context.m_capabilities,
        );
        context.m_tessellateProgram.link();
        context
            .m_state
            .borrow_mut()
            .bindProgram(context.m_tessellateProgram.id());
        glutils::Uniform1iByName(
            context.m_tessellateProgram.id(),
            GLSL_gaussianIntegralTexture,
            GAUSSIAN_INTEGRAL_TEXTURE_IDX as GLint,
        );
        bindUniformBlock(&execution, context.m_tessellateProgram.id());
        if !context.m_capabilities.ARB_shader_storage_buffer_object() {
            glutils::Uniform1iByName(
                context.m_tessellateProgram.id(),
                GLSL_pathBuffer,
                PATH_BUFFER_IDX as GLint,
            );
            glutils::Uniform1iByName(
                context.m_tessellateProgram.id(),
                GLSL_contourBuffer,
                CONTOUR_BUFFER_IDX as GLint,
            );
        }

        context
            .m_state
            .borrow_mut()
            .bindVAO(context.m_tessellateVAO.id());
        for index in 0..4 {
            recordGLCommand(GLCommand::EnableVertexAttribArray(index));
            recordGLCommand(GLCommand::VertexAttribDivisor(index, 1));
        }
        context
            .m_state
            .borrow_mut()
            .bindBuffer(GL_ELEMENT_ARRAY_BUFFER, context.m_tessSpanIndexBuffer.id());
        recordGLCommand(GLCommand::BufferData {
            target: GL_ELEMENT_ARRAY_BUFFER,
            size: std::mem::size_of_val(&gpu::kTessSpanIndices),
            data: Some(bytesOfSlice(&gpu::kTessSpanIndices)),
            usage: GL_STATIC_DRAW,
        });

        context.m_state.borrow_mut().bindVAO(context.m_drawVAO.id());
        let mut patchVertices =
            vec![gpu::PatchVertex::default(); gpu::kPatchVertexBufferCount as usize];
        let mut patchIndices = vec![0u16; gpu::kPatchIndexBufferCount as usize];
        unsafe {
            gpu::GeneratePatchBufferData(patchVertices.as_mut_ptr(), patchIndices.as_mut_ptr())
        };
        context
            .m_state
            .borrow_mut()
            .bindBuffer(GL_ARRAY_BUFFER, context.m_patchVerticesBuffer.id());
        recordGLCommand(GLCommand::BufferData {
            target: GL_ARRAY_BUFFER,
            size: std::mem::size_of_val(patchVertices.as_slice()),
            data: Some(bytesOfSlice(&patchVertices)),
            usage: GL_STATIC_DRAW,
        });
        context
            .m_state
            .borrow_mut()
            .bindBuffer(GL_ELEMENT_ARRAY_BUFFER, context.m_patchIndicesBuffer.id());
        recordGLCommand(GLCommand::BufferData {
            target: GL_ELEMENT_ARRAY_BUFFER,
            size: std::mem::size_of_val(patchIndices.as_slice()),
            data: Some(bytesOfSlice(&patchIndices)),
            usage: GL_STATIC_DRAW,
        });
        recordGLCommand(GLCommand::EnableVertexAttribArray(0));
        recordGLCommand(GLCommand::VertexAttribPointer {
            index: 0,
            size: 4,
            type_: GL_FLOAT,
            normalized: GL_FALSE,
            stride: std::mem::size_of::<gpu::PatchVertex>() as GLsizei,
            offset: 0,
        });
        recordGLCommand(GLCommand::EnableVertexAttribArray(1));
        recordGLCommand(GLCommand::VertexAttribPointer {
            index: 1,
            size: 4,
            type_: GL_FLOAT,
            normalized: GL_FALSE,
            stride: std::mem::size_of::<gpu::PatchVertex>() as GLsizei,
            offset: (std::mem::size_of::<f32>() * 4) as u32,
        });

        context
            .m_state
            .borrow_mut()
            .bindVAO(context.m_trianglesVAO.id());
        recordGLCommand(GLCommand::EnableVertexAttribArray(0));

        context
            .m_state
            .borrow_mut()
            .bindVAO(context.m_imageRectVAO.id());
        recordGLCommand(GLCommand::EnableVertexAttribArray(0));
        for index in IMAGE_FIRST_ATTRIB_IDX..=IMAGE_RECT_LAST_ATTRIB_IDX {
            recordGLCommand(GLCommand::EnableVertexAttribArray(index));
            recordGLCommand(GLCommand::VertexAttribDivisor(index, 1));
        }
        context
            .m_state
            .borrow_mut()
            .bindBuffer(GL_ARRAY_BUFFER, context.m_imageRectVertexBuffer.id());
        recordGLCommand(GLCommand::BufferData {
            target: GL_ARRAY_BUFFER,
            size: std::mem::size_of_val(&gpu::kImageRectVertices),
            data: Some(bytesOfSlice(&gpu::kImageRectVertices)),
            usage: GL_STATIC_DRAW,
        });
        recordGLCommand(GLCommand::VertexAttribPointer {
            index: 0,
            size: 4,
            type_: GL_FLOAT,
            normalized: GL_FALSE,
            stride: std::mem::size_of::<gpu::ImageRectVertex>() as GLsizei,
            offset: 0,
        });
        context
            .m_state
            .borrow_mut()
            .bindBuffer(GL_ELEMENT_ARRAY_BUFFER, context.m_imageRectIndexBuffer.id());
        recordGLCommand(GLCommand::BufferData {
            target: GL_ELEMENT_ARRAY_BUFFER,
            size: std::mem::size_of_val(&gpu::kImageRectIndices),
            data: Some(bytesOfSlice(&gpu::kImageRectIndices)),
            usage: GL_STATIC_DRAW,
        });

        context
            .m_state
            .borrow_mut()
            .bindVAO(context.m_imageMeshVAO.id());
        recordGLCommand(GLCommand::EnableVertexAttribArray(0));
        recordGLCommand(GLCommand::EnableVertexAttribArray(1));
        for index in IMAGE_FIRST_ATTRIB_IDX..=IMAGE_MESH_LAST_ATTRIB_IDX {
            recordGLCommand(GLCommand::EnableVertexAttribArray(index));
            recordGLCommand(GLCommand::VertexAttribDivisor(index, 1));
        }
        if let Some(pls) = context.m_plsImpl.as_mut() {
            pls.init((&*context.m_state).clone());
        }
    });
}

pub(crate) fn invalidateGLState(context: &mut RenderContextGLImpl) {
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        for (unit, texture) in [
            (TESS_VERTEX_TEXTURE_IDX, context.m_tessVertexTexture),
            (GRAD_TEXTURE_IDX, context.m_gradientTexture),
            (
                GAUSSIAN_INTEGRAL_TEXTURE_IDX,
                context.m_gaussianIntegralTexture.id(),
            ),
            (
                FEATHER_ATLAS_TEXTURE_IDX,
                context.m_featherAtlasTexture.id(),
            ),
        ] {
            recordGLCommand(GLCommand::ActiveTexture(GL_TEXTURE0 + unit));
            recordGLCommand(GLCommand::BindTexture(GL_TEXTURE_2D, texture));
        }
        context.m_state.borrow_mut().invalidate();
    });
}

pub(crate) fn scrubStateAfterOre(context: &mut RenderContextGLImpl) {
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        // Some MSAA drivers need Ore's FBO work flushed before our next flush.
        recordGLCommand(GLCommand::Flush);
        for unit in 0..=DEFAULT_BINDINGS_SET_SIZE {
            recordGLCommand(GLCommand::ActiveTexture(GL_TEXTURE0 + unit));
            recordGLCommand(GLCommand::BindTexture(GL_TEXTURE_2D, 0));
            recordGLCommand(GLCommand::BindTexture(GL_TEXTURE_CUBE_MAP, 0));
            recordGLCommand(GLCommand::BindSampler(unit, 0));
        }
        recordGLCommand(GLCommand::ActiveTexture(GL_TEXTURE0));
        invalidateGLState(context);
        execution.domain().clearOreStateDirty();
    });
}

pub(crate) fn unbindGLInternalResources(context: &mut RenderContextGLImpl) {
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        let mut state = context.m_state.borrow_mut();
        state.bindVAO(0);
        state.bindBuffer(GL_ELEMENT_ARRAY_BUFFER, 0);
        state.bindBuffer(GL_ARRAY_BUFFER, 0);
        state.bindBuffer(GL_UNIFORM_BUFFER, 0);
        drop(state);
        recordGLCommand(GLCommand::BindFramebuffer(GL_FRAMEBUFFER, 0));
        for unit in 0..=DEFAULT_BINDINGS_SET_SIZE {
            recordGLCommand(GLCommand::ActiveTexture(GL_TEXTURE0 + unit));
            recordGLCommand(GLCommand::BindTexture(GL_TEXTURE_2D, 0));
        }
    });
}

pub(crate) fn makeRenderBuffer(
    context: &mut RenderContextGLImpl,
    bufferType: RenderBufferType,
    flags: RenderBufferFlags,
    sizeInBytes: usize,
) -> rcp<RenderBuffer> {
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        let owner = Box::new(RenderBufferGLImpl::new(
            bufferType,
            flags,
            sizeInBytes,
            (&*context.m_state).clone(),
        ));
        unsafe { rcp::from_ptr(Box::into_raw(owner).cast::<RenderBuffer>()) }
    })
}

pub(crate) fn adoptImageTexture(
    context: &RenderContextGLImpl,
    width: u32,
    height: u32,
    textureID: GLuint,
) -> rcp<RiveTexture> {
    let derived = make_rcp(|| {
        TextureGLImpl::new(width, height, textureID, (&*context.rust_execution).clone())
    });
    unsafe { static_rcp_cast(derived) }
}

pub(crate) fn makeImageTexture(
    context: &mut RenderContextGLImpl,
    width: u32,
    height: u32,
    mipLevelCount: u32,
    format: GPUTextureFormat,
    imageData: &[u8],
    blockWidth: u8,
    blockHeight: u8,
    _srgb: bool,
    generateRemainingMips: bool,
) -> rcp<RiveTexture> {
    let (sizedInternal, compressed, bytesPerBlock) = match format {
        GPUTextureFormat::rgba32 => {
            assert_eq!((blockWidth, blockHeight), (1, 1));
            (GL_RGBA8, false, 4usize)
        }
        GPUTextureFormat::bc7 => (GL_COMPRESSED_RGBA_BPTC_UNORM, true, 16),
        GPUTextureFormat::etc2 => (GL_COMPRESSED_RGBA8_ETC2_EAC, true, 16),
        GPUTextureFormat::astc => {
            let index = crate::mechanical_port::source::decoders::include::rive::decoders::astc_footprints_hpp::astcFootprintIndex(
                blockWidth,
                blockHeight,
            );
            if index < 0 {
                debug_assert!(false, "unsupported ASTC block footprint");
                return rcp::new();
            }
            (GL_COMPRESSED_RGBA_ASTC_4x4_KHR + index as GLenum, true, 16)
        }
        _ => {
            debug_assert!(false, "unsupported format");
            return rcp::new();
        }
    };
    assert!(!(generateRemainingMips && compressed));
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        let textureID = generateGLObject(GLObjectKind::Texture);
        recordGLCommand(GLCommand::ActiveTexture(GL_TEXTURE0 + IMAGE_TEXTURE_IDX));
        recordGLCommand(GLCommand::BindTexture(GL_TEXTURE_2D, textureID));
        recordGLCommand(GLCommand::TexStorage2D {
            target: GL_TEXTURE_2D,
            levels: mipLevelCount,
            internal_format: sizedInternal,
            width,
            height,
        });
        if !imageData.is_empty() {
            let levelsToUpload = if generateRemainingMips {
                1
            } else {
                mipLevelCount
            };
            let mut offset = 0usize;
            for level in 0..levelsToUpload {
                let levelWidth = 1u32.max(width >> level);
                let levelHeight = 1u32.max(height >> level);
                let blocksX = levelWidth.div_ceil(blockWidth as u32);
                let blocksY = levelHeight.div_ceil(blockHeight as u32);
                let levelBytes = blocksX as usize * blocksY as usize * bytesPerBlock;
                let bytes = imageData[offset..offset + levelBytes].to_vec();
                if compressed {
                    recordGLCommand(GLCommand::CompressedTexSubImage2D {
                        target: GL_TEXTURE_2D,
                        level,
                        x: 0,
                        y: 0,
                        width: levelWidth,
                        height: levelHeight,
                        format: sizedInternal,
                        data: bytes,
                    });
                } else {
                    recordGLCommand(GLCommand::TexSubImage2D {
                        target: GL_TEXTURE_2D,
                        level,
                        x: 0,
                        y: 0,
                        width: levelWidth,
                        height: levelHeight,
                        format: GL_RGBA,
                        type_: GL_UNSIGNED_BYTE,
                        data: bytes,
                    });
                }
                offset += levelBytes;
            }
            if generateRemainingMips && mipLevelCount > 1 {
                recordGLCommand(GLCommand::GenerateMipmap(GL_TEXTURE_2D));
            }
        }
        adoptImageTexture(context, width, height, textureID)
    })
}

pub(crate) unsafe fn ensureCanvasBacking(
    context: &mut RenderContextGLImpl,
    canvas: *mut RenderCanvas,
) {
    let canvas = unsafe { &mut *canvas };
    if canvas.isBacked() {
        return;
    }
    let (width, height) = (canvas.width(), canvas.height());
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        let textureID = generateGLObject(GLObjectKind::Texture);
        recordGLCommand(GLCommand::ActiveTexture(GL_TEXTURE0));
        recordGLCommand(GLCommand::BindTexture(GL_TEXTURE_2D, textureID));
        recordGLCommand(GLCommand::TexStorage2D {
            target: GL_TEXTURE_2D,
            levels: 1,
            internal_format: GL_RGBA8,
            width,
            height,
        });
        recordGLCommand(GLCommand::BindTexture(GL_TEXTURE_2D, 0));
        let source = make_rcp(|| TextureGLImpl::new(width, height, textureID, execution.clone()));
        let source: rcp<RiveTexture> = unsafe { static_rcp_cast(source) };
        let target = make_rcp(|| TextureRenderTargetGL::new(width, height, execution.clone()));
        unsafe {
            (&mut *target.get()).setTargetTexture(textureID);
            (&mut *target.get()).setBottomUp(false);
        };
        let target: rcp<RenderTarget> = unsafe { static_rcp_cast(target) };
        canvas.setBacking(source, target);
    });
}

pub(crate) fn makeOreContext(
    context: &mut RenderContextGLImpl,
) -> Option<Box<crate::mechanical_port::source::include::rive::factory_hpp::OreContext>> {
    super::ore_context_gl_decl::ContextGL::Make((&*context.rust_execution).clone()).map(|context| {
        Box::new(
            crate::mechanical_port::source::include::rive::factory_hpp::OreContext::GL(
                std::rc::Rc::new(std::cell::RefCell::new(*context)),
            ),
        )
    })
}

fn makeUniformBufferRing(
    context: &RenderContextGLImpl,
    capacityInBytes: usize,
) -> Option<Box<dyn BufferRingContract>> {
    (capacityInBytes != 0).then(|| {
        Box::new(BufferRingGLImpl::new(
            GL_UNIFORM_BUFFER,
            capacityInBytes,
            (&*context.m_state).clone(),
            (&*context.rust_execution).clone(),
        )) as Box<dyn BufferRingContract>
    })
}

fn makeStorageBufferRing(
    context: &RenderContextGLImpl,
    capacityInBytes: usize,
    structure: gpu::StorageBufferStructure,
) -> Option<Box<dyn BufferRingContract>> {
    if capacityInBytes == 0 {
        None
    } else if context.m_capabilities.ARB_shader_storage_buffer_object() {
        Some(Box::new(StorageBufferRingGLImpl::new(
            capacityInBytes,
            structure,
            (&*context.m_state).clone(),
            (&*context.rust_execution).clone(),
        )))
    } else {
        Some(Box::new(TexelBufferRingWebGL::new(
            capacityInBytes,
            structure,
            (&*context.m_state).clone(),
            (&*context.rust_execution).clone(),
        )))
    }
}

fn makeVertexBufferRing(
    context: &RenderContextGLImpl,
    capacityInBytes: usize,
) -> Option<Box<dyn BufferRingContract>> {
    (capacityInBytes != 0).then(|| {
        Box::new(BufferRingGLImpl::new(
            GL_ARRAY_BUFFER,
            capacityInBytes,
            (&*context.m_state).clone(),
            (&*context.rust_execution).clone(),
        )) as Box<dyn BufferRingContract>
    })
}

pub(crate) fn resizeGradientTexture(context: &mut RenderContextGLImpl, width: u32, height: u32) {
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        recordGLCommand(GLCommand::DeleteTexture(context.m_gradientTexture));
        context.m_gradientTexture = if width == 0 || height == 0 {
            0
        } else {
            let texture = generateGLObject(GLObjectKind::Texture);
            recordGLCommand(GLCommand::ActiveTexture(GL_TEXTURE0 + GRAD_TEXTURE_IDX));
            recordGLCommand(GLCommand::BindTexture(GL_TEXTURE_2D, texture));
            recordGLCommand(GLCommand::TexStorage2D {
                target: GL_TEXTURE_2D,
                levels: 1,
                internal_format: GL_RGBA8,
                width,
                height,
            });
            glutils::SetTexture2DSamplingParams(
                GL_LINEAR,
                GL_LINEAR,
                GL_REPEAT as GLint,
                GL_REPEAT as GLint,
            );
            texture
        };
        recordGLCommand(GLCommand::BindFramebuffer(
            GL_FRAMEBUFFER,
            context.m_colorRampFBO.id(),
        ));
        recordGLCommand(GLCommand::FramebufferTexture2D {
            target: GL_FRAMEBUFFER,
            attachment: GL_COLOR_ATTACHMENT0,
            texture_target: GL_TEXTURE_2D,
            texture: context.m_gradientTexture,
            level: 0,
        });
    });
}

pub(crate) fn resizeTessellationTexture(
    context: &mut RenderContextGLImpl,
    width: u32,
    height: u32,
) {
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        recordGLCommand(GLCommand::DeleteTexture(context.m_tessVertexTexture));
        context.m_tessVertexTexture = if width == 0 || height == 0 {
            0
        } else {
            let texture = generateGLObject(GLObjectKind::Texture);
            recordGLCommand(GLCommand::ActiveTexture(
                GL_TEXTURE0 + TESS_VERTEX_TEXTURE_IDX,
            ));
            recordGLCommand(GLCommand::BindTexture(GL_TEXTURE_2D, texture));
            recordGLCommand(GLCommand::TexStorage2D {
                target: GL_TEXTURE_2D,
                levels: 1,
                internal_format: GL_RGBA32UI,
                width,
                height,
            });
            glutils::SetTexture2DSamplingParams(
                GL_NEAREST,
                GL_NEAREST,
                GL_CLAMP_TO_EDGE as GLint,
                GL_CLAMP_TO_EDGE as GLint,
            );
            texture
        };
        recordGLCommand(GLCommand::BindFramebuffer(
            GL_FRAMEBUFFER,
            context.m_tessellateFBO.id(),
        ));
        recordGLCommand(GLCommand::FramebufferTexture2D {
            target: GL_FRAMEBUFFER,
            attachment: GL_COLOR_ATTACHMENT0,
            texture_target: GL_TEXTURE_2D,
            texture: context.m_tessVertexTexture,
            level: 0,
        });
    });
}

fn compileFeatherAtlasProgram(
    program: &mut FeatherAtlasProgram,
    vertexShaderID: GLuint,
    defines: &[&str],
    sources: &[&str],
    capabilities: &GLCapabilities,
    state: &GLStateOwner,
    execution: &GLExecutionStamp,
) {
    program.m_program.moveAssign(Program::new());
    recordGLCommand(GLCommand::AttachShader(
        program.m_program.id(),
        vertexShaderID,
    ));
    program.m_program.compileAndAttachShaderParts(
        GL_FRAGMENT_SHADER,
        defines,
        sources,
        capabilities,
    );
    program.m_program.link();
    state.borrow_mut().bindProgram(program.m_program.id());
    bindUniformBlock(execution, program.m_program.id());
    glutils::Uniform1iByName(
        program.m_program.id(),
        GLSL_tessVertexTexture,
        TESS_VERTEX_TEXTURE_IDX as GLint,
    );
    glutils::Uniform1iByName(
        program.m_program.id(),
        GLSL_gaussianIntegralTexture,
        GAUSSIAN_INTEGRAL_TEXTURE_IDX as GLint,
    );
    if !capabilities.ARB_shader_storage_buffer_object() {
        glutils::Uniform1iByName(
            program.m_program.id(),
            GLSL_pathBuffer,
            PATH_BUFFER_IDX as GLint,
        );
        glutils::Uniform1iByName(
            program.m_program.id(),
            GLSL_contourBuffer,
            CONTOUR_BUFFER_IDX as GLint,
        );
    }
    if !capabilities.ANGLE_base_vertex_base_instance_shader_builtin() {
        program.m_baseInstanceUniformLocation = execution.domain().uniformLocation(
            program.m_program.id(),
            glutils::BASE_INSTANCE_UNIFORM_NAME.as_bytes(),
        );
    }
}

fn buildFeatherAtlasRenderPipelines(context: &mut RenderContextGLImpl) {
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        let mut defines = vec![
            GLSL_DRAW_PATH,
            GLSL_ENABLE_FEATHER,
            GLSL_ENABLE_INSTANCE_INDEX,
        ];
        if !context.m_capabilities.ARB_shader_storage_buffer_object() {
            defines.push(GLSL_DISABLE_SHADER_STORAGE_BUFFERS);
        }
        context.m_featherAtlasFillPipelineState = gpu::FEATHER_ATLAS_FILL_PIPELINE_STATE;
        context.m_featherAtlasStrokePipelineState = gpu::FEATHER_ATLAS_STROKE_PIPELINE_STATE;
        match context.m_featherAtlasRenderType {
            FeatherAtlasRenderType::r16f | FeatherAtlasRenderType::r32f => {}
            FeatherAtlasRenderType::r32uiFramebufferFetch => {
                defines.push(GLSL_ATLAS_RENDER_TARGET_R32UI_FRAMEBUFFER_FETCH);
                context.m_featherAtlasFillPipelineState.blendEquation = gpu::BlendEquation::none;
                context.m_featherAtlasStrokePipelineState.blendEquation = gpu::BlendEquation::none;
            }
            FeatherAtlasRenderType::r32uiPixelLocalStorageANGLE => {
                defines.push(GLSL_ATLAS_RENDER_TARGET_R32UI_PLS_ANGLE);
                context.m_featherAtlasFillPipelineState.blendEquation = gpu::BlendEquation::none;
                context.m_featherAtlasFillPipelineState.colorWriteEnabled = false;
                context.m_featherAtlasStrokePipelineState.blendEquation = gpu::BlendEquation::none;
                context.m_featherAtlasStrokePipelineState.colorWriteEnabled = false;
            }
            FeatherAtlasRenderType::rgba8 => {
                defines.push(GLSL_ATLAS_RENDER_TARGET_RGBA8_UNORM);
            }
            FeatherAtlasRenderType::r8PixelLocalStorageEXT
            | FeatherAtlasRenderType::r32iAtomicTexture => {
                panic!("atlas type is excluded by the frozen RIVE_WEBGL profile")
            }
        }
        let sources = [
            GLSL_CONSTANTS,
            GLSL_FLUSH_UNIFORMS,
            GLSL_COMMON,
            GLSL_DRAW_PATH_COMMON,
            GLSL_RENDER_ATLAS,
        ];
        context.m_featherAtlasVertexShader.compileParts(
            GL_VERTEX_SHADER,
            &defines,
            &sources,
            &context.m_capabilities,
        );
        defines.push(GLSL_ATLAS_FEATHERED_FILL);
        compileFeatherAtlasProgram(
            &mut context.m_featherAtlasFillProgram,
            context.m_featherAtlasVertexShader.id(),
            &defines,
            &sources,
            &context.m_capabilities,
            &context.m_state,
            &execution,
        );
        defines.pop();
        defines.push(GLSL_ATLAS_FEATHERED_STROKE);
        compileFeatherAtlasProgram(
            &mut context.m_featherAtlasStrokeProgram,
            context.m_featherAtlasVertexShader.id(),
            &defines,
            &sources,
            &context.m_capabilities,
            &context.m_state,
            &execution,
        );
        defines.pop();

        if needsFeatherAtlasResolveDraw(context.m_featherAtlasRenderType) {
            context.m_featherAtlasResolveVertexShader.compile(
                GL_VERTEX_SHADER,
                GLSL_RESOLVE_ATLAS,
                &context.m_capabilities,
            );
            context
                .m_featherAtlasResolveProgram
                .moveAssign(Program::new());
            recordGLCommand(GLCommand::AttachShader(
                context.m_featherAtlasResolveProgram.id(),
                context.m_featherAtlasResolveVertexShader.id(),
            ));
            let resolveSources = [
                GLSL_CONSTANTS,
                GLSL_FLUSH_UNIFORMS,
                GLSL_COMMON,
                GLSL_RESOLVE_ATLAS,
            ];
            context
                .m_featherAtlasResolveProgram
                .compileAndAttachShaderParts(
                    GL_FRAGMENT_SHADER,
                    &defines,
                    &resolveSources,
                    &context.m_capabilities,
                );
            context.m_featherAtlasResolveProgram.link();
            if context.m_featherAtlasRenderType == FeatherAtlasRenderType::rgba8 {
                context
                    .m_state
                    .borrow_mut()
                    .bindProgram(context.m_featherAtlasResolveProgram.id());
                glutils::Uniform1iByName(
                    context.m_featherAtlasResolveProgram.id(),
                    GLSL_atlasRenderTexture,
                    0,
                );
            }
        }
    });
}

fn featherAtlasRenderFormat(renderType: FeatherAtlasRenderType) -> GLenum {
    match renderType {
        FeatherAtlasRenderType::r16f => GL_R16F,
        FeatherAtlasRenderType::r32f => GL_R32F,
        FeatherAtlasRenderType::r32uiFramebufferFetch
        | FeatherAtlasRenderType::r32uiPixelLocalStorageANGLE => GL_R32UI,
        FeatherAtlasRenderType::r8PixelLocalStorageEXT => GL_R8,
        FeatherAtlasRenderType::r32iAtomicTexture => GL_R32I,
        FeatherAtlasRenderType::rgba8 => GL_RGBA8,
    }
}

pub(crate) fn resizeFeatherAtlasTexture(
    context: &mut RenderContextGLImpl,
    width: u32,
    height: u32,
) {
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        context
            .m_featherAtlasRenderTexture
            .moveAssign(GLTexture::Zero());
        context.m_featherAtlasTexture.moveAssign(GLTexture::Zero());
        context
            .m_featherAtlasRenderFBO
            .moveAssign(Framebuffer::Zero());
        context
            .m_featherAtlasResolveFBO
            .moveAssign(Framebuffer::Zero());
        if width == 0 || height == 0 {
            return;
        }
        let renderFormat = featherAtlasRenderFormat(context.m_featherAtlasRenderType);
        let canSample = renderFormat == GL_R8
            || renderFormat == GL_R16F && context.m_capabilities.OES_texture_half_float_linear();
        if !canSample {
            context
                .m_featherAtlasRenderTexture
                .moveAssign(GLTexture::new());
            recordGLCommand(GLCommand::ActiveTexture(GL_TEXTURE0));
            recordGLCommand(GLCommand::BindTexture(
                GL_TEXTURE_2D,
                context.m_featherAtlasRenderTexture.id(),
            ));
            recordGLCommand(GLCommand::TexStorage2D {
                target: GL_TEXTURE_2D,
                levels: 1,
                internal_format: renderFormat,
                width,
                height,
            });
            glutils::SetTexture2DSamplingParams(
                GL_NEAREST,
                GL_NEAREST,
                GL_CLAMP_TO_EDGE as GLint,
                GL_CLAMP_TO_EDGE as GLint,
            );
        }
        context.m_featherAtlasTexture.moveAssign(GLTexture::new());
        recordGLCommand(GLCommand::ActiveTexture(
            GL_TEXTURE0 + FEATHER_ATLAS_TEXTURE_IDX,
        ));
        recordGLCommand(GLCommand::BindTexture(
            GL_TEXTURE_2D,
            context.m_featherAtlasTexture.id(),
        ));
        recordGLCommand(GLCommand::TexStorage2D {
            target: GL_TEXTURE_2D,
            levels: 1,
            internal_format: if canSample { renderFormat } else { GL_R8 },
            width,
            height,
        });
        glutils::SetTexture2DSamplingParams(
            GL_LINEAR,
            GL_LINEAR,
            GL_CLAMP_TO_EDGE as GLint,
            GL_CLAMP_TO_EDGE as GLint,
        );
        if context.m_featherAtlasVertexShader.id() == 0 {
            buildFeatherAtlasRenderPipelines(context);
        }

        context
            .m_featherAtlasRenderFBO
            .moveAssign(Framebuffer::new());
        recordGLCommand(GLCommand::BindFramebuffer(
            GL_FRAMEBUFFER,
            context.m_featherAtlasRenderFBO.id(),
        ));
        match context.m_featherAtlasRenderType {
            FeatherAtlasRenderType::r16f
            | FeatherAtlasRenderType::r32f
            | FeatherAtlasRenderType::rgba8 => {
                let texture = if context.m_featherAtlasRenderTexture.id() != 0 {
                    context.m_featherAtlasRenderTexture.id()
                } else {
                    context.m_featherAtlasTexture.id()
                };
                recordGLCommand(GLCommand::FramebufferTexture2D {
                    target: GL_FRAMEBUFFER,
                    attachment: GL_COLOR_ATTACHMENT0,
                    texture_target: GL_TEXTURE_2D,
                    texture,
                    level: 0,
                });
                if context.m_featherAtlasRenderTexture.id() != 0 {
                    context
                        .m_featherAtlasResolveFBO
                        .moveAssign(Framebuffer::new());
                    recordGLCommand(GLCommand::BindFramebuffer(
                        GL_FRAMEBUFFER,
                        context.m_featherAtlasResolveFBO.id(),
                    ));
                    recordGLCommand(GLCommand::FramebufferTexture2D {
                        target: GL_FRAMEBUFFER,
                        attachment: GL_COLOR_ATTACHMENT0,
                        texture_target: GL_TEXTURE_2D,
                        texture: context.m_featherAtlasTexture.id(),
                        level: 0,
                    });
                }
            }
            FeatherAtlasRenderType::r32uiFramebufferFetch => {
                recordGLCommand(GLCommand::FramebufferTexture2D {
                    target: GL_FRAMEBUFFER,
                    attachment: GL_COLOR_ATTACHMENT0,
                    texture_target: GL_TEXTURE_2D,
                    texture: context.m_featherAtlasRenderTexture.id(),
                    level: 0,
                });
                recordGLCommand(GLCommand::FramebufferTexture2D {
                    target: GL_FRAMEBUFFER,
                    attachment: GL_COLOR_ATTACHMENT1,
                    texture_target: GL_TEXTURE_2D,
                    texture: context.m_featherAtlasTexture.id(),
                    level: 0,
                });
                recordGLCommand(GLCommand::DrawBuffers(vec![
                    GL_COLOR_ATTACHMENT0,
                    GL_COLOR_ATTACHMENT1,
                ]));
            }
            FeatherAtlasRenderType::r32uiPixelLocalStorageANGLE => {
                assert_ne!(context.m_featherAtlasRenderTexture.id(), 0);
                recordGLCommand(GLCommand::FramebufferTexturePixelLocalStorageANGLE {
                    plane: 0,
                    backing_texture: context.m_featherAtlasRenderTexture.id(),
                    level: 0,
                    layer: 0,
                    usage: GL_NONE,
                });
                recordGLCommand(GLCommand::FramebufferTexture2D {
                    target: GL_FRAMEBUFFER,
                    attachment: GL_COLOR_ATTACHMENT0,
                    texture_target: GL_TEXTURE_2D,
                    texture: context.m_featherAtlasTexture.id(),
                    level: 0,
                });
            }
            FeatherAtlasRenderType::r8PixelLocalStorageEXT
            | FeatherAtlasRenderType::r32iAtomicTexture => {
                panic!("atlas type is excluded by the frozen RIVE_WEBGL profile")
            }
        }
    });
}

pub(crate) fn resizeTransientPLSBacking(
    context: &mut RenderContextGLImpl,
    width: u32,
    height: u32,
    planeCount: u32,
) {
    if let Some(pls) = context.m_plsImpl.as_mut() {
        pls.resizeTransientPLSBacking(width, height, planeCount);
    } else {
        assert_eq!(width | height | planeCount, 0);
    }
}

pub(crate) fn resizeAtomicCoverageBacking(
    context: &mut RenderContextGLImpl,
    width: u32,
    height: u32,
) {
    if let Some(pls) = context.m_plsImpl.as_mut() {
        pls.resizeAtomicCoverageBacking(width, height);
    } else {
        assert_eq!(width | height, 0);
    }
}

fn shaderFeatureDefine(feature: gpu::ShaderFeatures) -> &'static str {
    match feature {
        gpu::ShaderFeatures::ENABLE_CLIPPING => "N",
        gpu::ShaderFeatures::ENABLE_CLIP_RECT => "AB",
        gpu::ShaderFeatures::ENABLE_ADVANCED_BLEND => "H",
        gpu::ShaderFeatures::ENABLE_FEATHER => "IB",
        gpu::ShaderFeatures::ENABLE_EVEN_ODD => "XC",
        gpu::ShaderFeatures::ENABLE_NESTED_CLIPPING => "DD",
        gpu::ShaderFeatures::ENABLE_HSL_BLEND_MODES => "GC",
        gpu::ShaderFeatures::ENABLE_DITHER => "PB",
        gpu::ShaderFeatures::ENABLE_MODULATED_IMAGE => "GB",
        gpu::ShaderFeatures::ENABLE_ANGULAR_GRADIENT => "JE",
        _ => panic!("combined or empty shader feature"),
    }
}

fn hasShaderFeature(features: gpu::ShaderFeatures, flag: gpu::ShaderFeatures) -> bool {
    features.0 & flag.0 != 0
}

fn hasMiscFlag(flags: gpu::ShaderMiscFlags, flag: gpu::ShaderMiscFlags) -> bool {
    flags.0 & flag.0 != 0
}

fn newDrawShader(
    context: &mut RenderContextGLImpl,
    shaderType: GLenum,
    drawType: gpu::DrawType,
    shaderFeatures: gpu::ShaderFeatures,
    interlockMode: gpu::InterlockMode,
    shaderMiscFlags: gpu::ShaderMiscFlags,
) -> DrawShader {
    // Upstream disables PLS atomics on WebGL and Android. This owner uses
    // the RIVE_WEBGL profile on both native harnesses and browser targets.
    if interlockMode == gpu::InterlockMode::atomics {
        return DrawShader { m_id: 0 };
    }
    let mut defines = Vec::new();
    if let Some(pls) = context
        .m_plsImpl
        .as_ref()
        .filter(|_| interlockMode != gpu::InterlockMode::depthStencil)
    {
        pls.pushShaderDefines(interlockMode, &mut defines);
    }
    if hasMiscFlag(
        shaderMiscFlags,
        gpu::ShaderMiscFlags::fixedFunctionColorOutput,
    ) {
        defines.push(GLSL_FIXED_FUNCTION_COLOR_OUTPUT);
    }
    if hasMiscFlag(shaderMiscFlags, gpu::ShaderMiscFlags::clockwiseFill) {
        defines.push(GLSL_CLOCKWISE_FILL);
    }
    if hasMiscFlag(shaderMiscFlags, gpu::ShaderMiscFlags::borrowedCoveragePass) {
        defines.push(GLSL_BORROWED_COVERAGE_PASS);
    }
    for bit in 0..gpu::ShaderFeatureCount {
        let feature = gpu::ShaderFeatures(1 << bit);
        if hasShaderFeature(shaderFeatures, feature) {
            assert!(
                hasShaderFeature(gpu::kVertexShaderFeaturesMask, feature)
                    || shaderType == GL_FRAGMENT_SHADER
            );
            if interlockMode == gpu::InterlockMode::depthStencil
                && feature == gpu::ShaderFeatures::ENABLE_ADVANCED_BLEND
                && context.m_capabilities.KHR_blend_equation_advanced()
            {
                defines.push(GLSL_ENABLE_KHR_BLEND);
            } else {
                defines.push(shaderFeatureDefine(feature));
            }
        }
    }
    if interlockMode == gpu::InterlockMode::depthStencil {
        defines.push(GLSL_RENDER_MODE_DEPTH_STENCIL);
    }
    assert!(context.platformFeatures().framebufferBottomUp);
    defines.push(GLSL_ENABLE_RENDER_TARGET_BOTTOM_UP);
    if !context.m_capabilities.ARB_shader_storage_buffer_object() {
        defines.push(GLSL_DISABLE_SHADER_STORAGE_BUFFERS);
    }
    match drawType {
        gpu::DrawType::midpointFanPatches
        | gpu::DrawType::midpointFanCenterAAPatches
        | gpu::DrawType::outerCurvePatches => {
            if shaderType == GL_VERTEX_SHADER {
                defines.push(GLSL_ENABLE_INSTANCE_INDEX);
            }
            defines.push(GLSL_DRAW_PATH);
        }
        gpu::DrawType::stencilMidpointFanBorrowedCoverage
        | gpu::DrawType::stencilDynamicMidpointFans
        | gpu::DrawType::stencilDynamicOuterCubics
        | gpu::DrawType::stencilMidpointFans
        | gpu::DrawType::stencilMidpointFanReset
        | gpu::DrawType::stencilMidpointFanWinding
        | gpu::DrawType::stencilMidpointFanCover
        | gpu::DrawType::stencilOuterCubicBorrowedCoverage
        | gpu::DrawType::stencilOuterCubicReset
        | gpu::DrawType::stencilOuterCubicWinding
        | gpu::DrawType::stencilOuterCubicCover
        | gpu::DrawType::stencilOuterCubics
        | gpu::DrawType::depthStrokes
        | gpu::DrawType::depthAAStrokes
        | gpu::DrawType::depthAAOuterHairline => {
            if gpu::drawTypeIsDepthStencilPolarStroke(drawType) {
                defines.push(GLSL_DS_POLAR_STROKE);
            } else if drawType == gpu::DrawType::depthAAOuterHairline {
                defines.push(GLSL_DS_HAIRLINE_STROKE);
            }
            if shaderType == GL_VERTEX_SHADER {
                defines.push(GLSL_ENABLE_BASE_VERTEX);
            }
            defines.push(GLSL_DRAW_PATH);
        }
        gpu::DrawType::clipReset => {}
        gpu::DrawType::interiorTriangulation => defines.push(GLSL_DRAW_INTERIOR_TRIANGLES),
        gpu::DrawType::featherAtlasBlit => defines.push(GLSL_FEATHER_ATLAS_BLIT),
        gpu::DrawType::imageRect => {
            assert_eq!(interlockMode, gpu::InterlockMode::atomics);
            defines.extend([GLSL_DRAW_IMAGE, GLSL_DRAW_IMAGE_RECT]);
        }
        gpu::DrawType::imageMesh => {
            defines.extend([GLSL_DRAW_IMAGE, GLSL_DRAW_IMAGE_MESH]);
        }
        gpu::DrawType::renderPassResolve => {
            assert_eq!(interlockMode, gpu::InterlockMode::atomics);
            defines.extend([GLSL_DRAW_RENDER_TARGET_UPDATE_BOUNDS, GLSL_RESOLVE_PLS]);
            if hasMiscFlag(
                shaderMiscFlags,
                gpu::ShaderMiscFlags::coalescedResolveAndTransfer,
            ) {
                assert_eq!(shaderType, GL_FRAGMENT_SHADER);
                defines.push(GLSL_COALESCED_PLS_RESOLVE_AND_TRANSFER);
            }
        }
        gpu::DrawType::renderPassInitialize => panic!("unreachable draw shader type"),
    }

    let optionallyFlat = if context.platformFeatures().avoidFlatVaryings {
        format!("#define {GLSL_OPTIONALLY_FLAT}\n")
    } else {
        format!("#define {GLSL_OPTIONALLY_FLAT} flat\n")
    };
    let mut sources = vec![
        optionallyFlat.as_str(),
        GLSL_CONSTANTS,
        GLSL_FLUSH_UNIFORMS,
        GLSL_COMMON,
    ];
    if shaderType == GL_FRAGMENT_SHADER
        && hasShaderFeature(shaderFeatures, gpu::ShaderFeatures::ENABLE_ADVANCED_BLEND)
    {
        sources.push(GLSL_ADVANCED_BLEND);
    }
    match interlockMode {
        gpu::InterlockMode::rasterOrdering | gpu::InterlockMode::clockwise => match drawType {
            gpu::DrawType::midpointFanPatches
            | gpu::DrawType::midpointFanCenterAAPatches
            | gpu::DrawType::outerCurvePatches
            | gpu::DrawType::interiorTriangulation => {
                sources.extend([
                    GLSL_DRAW_PATH_COMMON,
                    GLSL_GRADIENT_PACKING_COMMON,
                    GLSL_DRAW_PATH_VERT,
                ]);
                sources.push(if interlockMode == gpu::InterlockMode::clockwise {
                    if hasMiscFlag(shaderMiscFlags, gpu::ShaderMiscFlags::clipUpdateOnly) {
                        GLSL_DRAW_CLOCKWISE_CLIP_FRAG
                    } else {
                        GLSL_DRAW_CLOCKWISE_PATH_FRAG
                    }
                } else {
                    GLSL_DRAW_RASTER_ORDER_PATH_FRAG
                });
            }
            gpu::DrawType::featherAtlasBlit => {
                sources.extend([
                    GLSL_DRAW_PATH_COMMON,
                    GLSL_GRADIENT_PACKING_COMMON,
                    GLSL_DRAW_PATH_VERT,
                    GLSL_DRAW_MESH_FRAG,
                ]);
            }
            gpu::DrawType::imageMesh => {
                sources.extend([GLSL_DRAW_IMAGE_MESH_VERT, GLSL_DRAW_MESH_FRAG]);
            }
            _ => panic!("unreachable raster-ordering draw shader"),
        },
        gpu::InterlockMode::atomics => unreachable!("PLS atomics are compiled out"),
        gpu::InterlockMode::depthStencil => match drawType {
            gpu::DrawType::stencilMidpointFanBorrowedCoverage
            | gpu::DrawType::stencilDynamicMidpointFans
            | gpu::DrawType::stencilDynamicOuterCubics
            | gpu::DrawType::stencilMidpointFans
            | gpu::DrawType::stencilMidpointFanReset
            | gpu::DrawType::stencilMidpointFanWinding
            | gpu::DrawType::stencilMidpointFanCover
            | gpu::DrawType::stencilOuterCubicBorrowedCoverage
            | gpu::DrawType::stencilOuterCubicReset
            | gpu::DrawType::stencilOuterCubicWinding
            | gpu::DrawType::stencilOuterCubicCover
            | gpu::DrawType::stencilOuterCubics
            | gpu::DrawType::depthStrokes
            | gpu::DrawType::depthAAStrokes
            | gpu::DrawType::depthAAOuterHairline => {
                sources.extend([
                    GLSL_DRAW_PATH_COMMON,
                    GLSL_GRADIENT_PACKING_COMMON,
                    GLSL_DRAW_DEPTHSTENCIL_PATH,
                ]);
            }
            gpu::DrawType::interiorTriangulation | gpu::DrawType::featherAtlasBlit => {
                sources.extend([
                    GLSL_DRAW_PATH_COMMON,
                    GLSL_GRADIENT_PACKING_COMMON,
                    GLSL_DRAW_PATH_VERT,
                    GLSL_DRAW_DEPTHSTENCIL_MESH_FRAG,
                ]);
            }
            gpu::DrawType::clipReset => sources.push(GLSL_STENCIL_DRAW),
            gpu::DrawType::imageMesh => {
                sources.extend([GLSL_DRAW_IMAGE_MESH_VERT, GLSL_DRAW_DEPTHSTENCIL_MESH_FRAG]);
            }
            _ => panic!("unreachable MSAA draw shader"),
        },
        gpu::InterlockMode::clockwiseAtomic => panic!("unreachable clockwiseAtomic GL mode"),
    }
    DrawShader {
        m_id: glutils::CompileShaderParts(
            shaderType,
            &defines,
            &sources,
            &context.m_capabilities,
            glutils::DebugPrintErrorAndAbort::no,
        ),
    }
}

impl Drop for DrawShader {
    fn drop(&mut self) {
        if self.m_id != 0 {
            recordGLCommand(GLCommand::DeleteShader(self.m_id));
        }
    }
}

fn getVertexShaderSynchronous(
    context: &mut RenderContextGLImpl,
    drawType: gpu::DrawType,
    mut shaderFeatures: gpu::ShaderFeatures,
    interlockMode: gpu::InterlockMode,
) -> *const DrawShader {
    shaderFeatures.0 &= gpu::kVertexShaderFeaturesMask.0;
    let key = crate::mechanical_port::source::renderer::src::gpu_cpp::ShaderUniqueKey(
        drawType,
        shaderFeatures,
        interlockMode,
        gpu::ShaderMiscFlags::none,
    );
    if !context
        .m_pipelineManager
        .base
        .m_vertexShaderMap
        .contains_key(&key)
    {
        context
            .m_pipelineManager
            .base
            .m_vertexShaderMap
            .insert(key, None);
        let shader = Box::new(newDrawShader(
            context,
            GL_VERTEX_SHADER,
            drawType,
            shaderFeatures,
            interlockMode,
            gpu::ShaderMiscFlags::none,
        ));
        context
            .m_pipelineManager
            .base
            .m_vertexShaderMap
            .insert(key, Some(shader));
        context
            .m_pipelineManager
            .base
            .m_sharedObjectReadyCV
            .notify_all();
    }
    context.m_pipelineManager.base.m_vertexShaderMap[&key]
        .as_deref()
        .map(std::ptr::from_ref)
        .expect("vertex shader cache entry is published")
}

fn getFragmentShaderSynchronous(
    context: &mut RenderContextGLImpl,
    drawType: gpu::DrawType,
    shaderFeatures: gpu::ShaderFeatures,
    interlockMode: gpu::InterlockMode,
    miscFlags: gpu::ShaderMiscFlags,
) -> *const DrawShader {
    let key = crate::mechanical_port::source::renderer::src::gpu_cpp::ShaderUniqueKey(
        drawType,
        shaderFeatures,
        interlockMode,
        miscFlags,
    );
    if !context
        .m_pipelineManager
        .base
        .m_fragmentShaderMap
        .contains_key(&key)
    {
        context
            .m_pipelineManager
            .base
            .m_fragmentShaderMap
            .insert(key, None);
        let shader = Box::new(newDrawShader(
            context,
            GL_FRAGMENT_SHADER,
            drawType,
            shaderFeatures,
            interlockMode,
            miscFlags,
        ));
        context
            .m_pipelineManager
            .base
            .m_fragmentShaderMap
            .insert(key, Some(shader));
        context
            .m_pipelineManager
            .base
            .m_sharedObjectReadyCV
            .notify_all();
    }
    context.m_pipelineManager.base.m_fragmentShaderMap[&key]
        .as_deref()
        .map(std::ptr::from_ref)
        .expect("fragment shader cache entry is published")
}

fn newDrawProgram(
    context: &mut RenderContextGLImpl,
    createType: PipelineCreateType,
    drawType: gpu::DrawType,
    shaderFeatures: gpu::ShaderFeatures,
    interlockMode: gpu::InterlockMode,
    shaderMiscFlags: gpu::ShaderMiscFlags,
    #[cfg(feature = "with-rive-tools")] synthesizedFailureType: gpu::SynthesizedFailureType,
) -> DrawProgram {
    let mut program = DrawProgram {
        m_fragmentShader: std::ptr::null(),
        m_vertexShader: std::ptr::null(),
        m_pipelineStatus: PipelineStatus::notReady,
        m_id: 0,
        m_baseVertexUniformLocation: -1,
        m_baseInstanceUniformLocation: -1,
        m_state: ManuallyDrop::new((&*context.m_state).clone()),
        #[cfg(feature = "with-rive-tools")]
        m_synthesizedFailureType: synthesizedFailureType,
    };
    #[cfg(feature = "with-rive-tools")]
    if synthesizedFailureType == gpu::SynthesizedFailureType::shaderCompilation {
        program.m_pipelineStatus = PipelineStatus::errored;
        return program;
    }
    program.m_vertexShader =
        getVertexShaderSynchronous(context, drawType, shaderFeatures, interlockMode);
    program.m_fragmentShader = getFragmentShaderSynchronous(
        context,
        drawType,
        shaderFeatures,
        interlockMode,
        shaderMiscFlags,
    );
    program.m_id = createGLProgram();
    unsafe {
        recordGLCommand(GLCommand::AttachShader(
            program.m_id,
            (*program.m_vertexShader).id(),
        ));
        recordGLCommand(GLCommand::AttachShader(
            program.m_id,
            (*program.m_fragmentShader).id(),
        ));
    }
    glutils::LinkProgram(program.m_id, glutils::DebugPrintErrorAndAbort::no);
    let _ = advanceDrawProgram(
        &mut program,
        context,
        createType,
        drawType,
        shaderFeatures,
        interlockMode,
        shaderMiscFlags,
    );
    program
}

fn advanceDrawProgram(
    program: &mut DrawProgram,
    context: &mut RenderContextGLImpl,
    createType: PipelineCreateType,
    drawType: gpu::DrawType,
    shaderFeatures: gpu::ShaderFeatures,
    interlockMode: gpu::InterlockMode,
    shaderMiscFlags: gpu::ShaderMiscFlags,
) -> bool {
    assert_eq!(program.m_pipelineStatus, PipelineStatus::notReady);
    let execution = (&*context.rust_execution).clone();
    if createType == PipelineCreateType::r#async
        && context.m_capabilities.KHR_parallel_shader_compile()
        && execution
            .domain()
            .programParameter(program.m_id, GL_COMPLETION_STATUS_KHR)
            == 0
    {
        return false;
    }
    #[cfg(feature = "with-rive-tools")]
    if program.m_synthesizedFailureType == gpu::SynthesizedFailureType::pipelineCreation {
        program.m_pipelineStatus = PipelineStatus::errored;
        return false;
    }
    if execution
        .domain()
        .programParameter(program.m_id, GL_LINK_STATUS)
        == GL_FALSE as GLint
    {
        if cfg!(debug_assertions) {
            unsafe {
                if execution
                    .domain()
                    .shaderParameter((*program.m_vertexShader).id(), GL_COMPILE_STATUS)
                    == GL_FALSE as GLint
                {
                    glutils::PrintShaderCompilationErrors((*program.m_vertexShader).id());
                }
                if execution
                    .domain()
                    .shaderParameter((*program.m_fragmentShader).id(), GL_COMPILE_STATUS)
                    == GL_FALSE as GLint
                {
                    glutils::PrintShaderCompilationErrors((*program.m_fragmentShader).id());
                }
            }
            glutils::PrintLinkProgramErrors(program.m_id);
        }
        program.m_pipelineStatus = PipelineStatus::errored;
        return false;
    }
    program.m_state.borrow_mut().bindProgram(program.m_id);
    bindUniformBlock(&execution, program.m_id);

    let isImageDraw = gpu::DrawTypeIsImageDraw(drawType);
    let tessellation = isTessellationDraw(drawType);
    let paintDraw = (tessellation
        || drawType == gpu::DrawType::interiorTriangulation
        || drawType == gpu::DrawType::featherAtlasBlit)
        && shaderMiscFlags.0
            & (gpu::ShaderMiscFlags::clipUpdateOnly.0
                | gpu::ShaderMiscFlags::borrowedCoveragePass.0)
            == 0;
    if tessellation {
        glutils::Uniform1iByName(
            program.m_id,
            GLSL_tessVertexTexture,
            TESS_VERTEX_TEXTURE_IDX as GLint,
        );
    }
    if paintDraw || interlockMode == gpu::InterlockMode::atomics {
        glutils::Uniform1iByName(program.m_id, GLSL_gradTexture, GRAD_TEXTURE_IDX as GLint);
    }
    if tessellation && hasShaderFeature(shaderFeatures, gpu::ShaderFeatures::ENABLE_FEATHER) {
        assert!(paintDraw || interlockMode == gpu::InterlockMode::atomics);
        glutils::Uniform1iByName(
            program.m_id,
            GLSL_gaussianIntegralTexture,
            GAUSSIAN_INTEGRAL_TEXTURE_IDX as GLint,
        );
    }
    if drawType == gpu::DrawType::featherAtlasBlit {
        glutils::Uniform1iByName(
            program.m_id,
            GLSL_featherAtlasTexture,
            FEATHER_ATLAS_TEXTURE_IDX as GLint,
        );
    }
    if isImageDraw
        || hasShaderFeature(shaderFeatures, gpu::ShaderFeatures::ENABLE_MODULATED_IMAGE)
            && interlockMode != gpu::InterlockMode::atomics
    {
        glutils::Uniform1iByName(program.m_id, GLSL_imageTexture, IMAGE_TEXTURE_IDX as GLint);
    }
    if !context.m_capabilities.ARB_shader_storage_buffer_object() {
        if paintDraw || interlockMode == gpu::InterlockMode::atomics {
            glutils::Uniform1iByName(program.m_id, GLSL_pathBuffer, PATH_BUFFER_IDX as GLint);
            glutils::Uniform1iByName(
                program.m_id,
                GLSL_paintAuxBuffer,
                PAINT_AUX_BUFFER_IDX as GLint,
            );
        }
        if tessellation {
            glutils::Uniform1iByName(
                program.m_id,
                GLSL_contourBuffer,
                CONTOUR_BUFFER_IDX as GLint,
            );
        }
    }
    if interlockMode == gpu::InterlockMode::depthStencil
        && hasShaderFeature(shaderFeatures, gpu::ShaderFeatures::ENABLE_ADVANCED_BLEND)
        && !context.m_capabilities.KHR_blend_equation_advanced()
        && !hasMiscFlag(
            shaderMiscFlags,
            gpu::ShaderMiscFlags::fixedFunctionColorOutput,
        )
    {
        glutils::Uniform1iByName(
            program.m_id,
            GLSL_dstColorTexture,
            DST_COLOR_TEXTURE_IDX as GLint,
        );
    }
    program.m_baseVertexUniformLocation = execution
        .domain()
        .uniformLocation(program.m_id, glutils::BASE_VERTEX_UNIFORM_NAME.as_bytes());
    if !context
        .m_capabilities
        .ANGLE_base_vertex_base_instance_shader_builtin()
    {
        program.m_baseInstanceUniformLocation = execution
            .domain()
            .uniformLocation(program.m_id, glutils::BASE_INSTANCE_UNIFORM_NAME.as_bytes());
    }
    program.m_pipelineStatus = PipelineStatus::ready;
    true
}

impl Drop for DrawProgram {
    fn drop(&mut self) {
        if self.m_id != 0 {
            self.m_state.borrow_mut().deleteProgram(self.m_id);
        }
        unsafe { ManuallyDrop::drop(&mut self.m_state) };
    }
}

fn createPipeline(
    context: &mut RenderContextGLImpl,
    createType: PipelineCreateType,
    props: &StandardPipelineProps,
) -> Box<DrawProgram> {
    Box::new(newDrawProgram(
        context,
        createType,
        props.drawType,
        props.shaderFeatures,
        props.interlockMode,
        props.shaderMiscFlags,
        #[cfg(feature = "with-rive-tools")]
        props.synthesizedFailureType,
    ))
}

fn pipelinePointer(context: &RenderContextGLImpl, key: u32) -> Option<*const DrawProgram> {
    context
        .m_pipelineManager
        .base
        .m_pipelines
        .get(&key)
        .and_then(Option::as_deref)
        .map(std::ptr::from_ref)
}

fn tryGetPipeline(
    context: &mut RenderContextGLImpl,
    input: &StandardPipelineProps,
) -> Option<*const DrawProgram> {
    let mut props = *input;
    let ubershaderFeatures = gpu::UbershaderFeaturesMaskFor(
        props.shaderFeatures,
        props.drawType,
        props.interlockMode,
        props.shaderMiscFlags,
        context.platformFeatures(),
    );
    let createType = match context.m_pipelineManager.base.m_mode {
        ShaderCompilationMode::allowAsynchronous => {
            if props.shaderFeatures == ubershaderFeatures {
                PipelineCreateType::sync
            } else {
                PipelineCreateType::r#async
            }
        }
        ShaderCompilationMode::onlyUbershaders => {
            props.shaderFeatures = ubershaderFeatures;
            PipelineCreateType::sync
        }
        ShaderCompilationMode::alwaysSynchronous => PipelineCreateType::sync,
    };
    let key = props.createKey(context.platformFeatures());
    #[cfg(feature = "with-rive-tools")]
    {
        if props.synthesizedFailureType == gpu::SynthesizedFailureType::ubershaderLoad
            && props.drawType != gpu::DrawType::renderPassResolve
        {
            return None;
        }
        if props.shaderFeatures == ubershaderFeatures {
            props.synthesizedFailureType = gpu::SynthesizedFailureType::none;
        }
    }
    if !context
        .m_pipelineManager
        .base
        .m_pipelines
        .contains_key(&key)
    {
        let pipeline = createPipeline(context, createType, &props);
        context
            .m_pipelineManager
            .base
            .m_pipelines
            .insert(key, Some(pipeline));
    }
    if let Some(pointer) = pipelinePointer(context, key) {
        let status = unsafe { (*pointer).m_pipelineStatus };
        if status == PipelineStatus::notReady {
            let mut pipeline = context
                .m_pipelineManager
                .base
                .m_pipelines
                .remove(&key)
                .and_then(|entry| entry)
                .expect("pending GL pipeline");
            let _ = advanceDrawProgram(
                &mut pipeline,
                context,
                if props.shaderFeatures == ubershaderFeatures {
                    PipelineCreateType::sync
                } else {
                    PipelineCreateType::r#async
                },
                props.drawType,
                props.shaderFeatures,
                props.interlockMode,
                props.shaderMiscFlags,
            );
            context
                .m_pipelineManager
                .base
                .m_pipelines
                .insert(key, Some(pipeline));
        }
    }
    if let Some(pointer) = pipelinePointer(context, key) {
        match unsafe { (*pointer).m_pipelineStatus } {
            PipelineStatus::ready => return Some(pointer),
            PipelineStatus::notReady | PipelineStatus::errored => {}
        }
    }
    if props.shaderFeatures == ubershaderFeatures {
        return None;
    }
    props.shaderFeatures = ubershaderFeatures;
    tryGetPipeline(context, &props)
}

pub(crate) fn queuePipelineIfNotFound(
    context: &mut RenderContextGLImpl,
    props: &StandardPipelineProps,
) -> bool {
    let key = props.createKey(context.platformFeatures());
    if context
        .m_pipelineManager
        .base
        .m_pipelines
        .contains_key(&key)
    {
        return false;
    }
    let pipeline = createPipeline(context, PipelineCreateType::r#async, props);
    context
        .m_pipelineManager
        .base
        .m_pipelines
        .insert(key, Some(pipeline));
    true
}

pub(crate) fn tryStartAsyncUbershaderCreation(
    context: &mut RenderContextGLImpl,
    interlockMode: gpu::InterlockMode,
) -> bool {
    if !context.m_capabilities.KHR_parallel_shader_compile() {
        return false;
    }
    // GL entry points execute in their owner's domain and restore any caller
    // domain. Program/shader creation below includes thread-current GL calls.
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        // Copy the immutable features so the callback can mutate the pipeline
        // manager without borrowing the context twice.
        let platformFeatures = *context.platformFeatures();
        crate::mechanical_port::source::renderer::src::gpu_cpp::ForEachUbershaderPermutation(
            interlockMode,
            &platformFeatures,
            |drawType, shaderFeatures, shaderMiscFlags| {
                if drawType == gpu::DrawType::renderPassResolve
                    && interlockMode != gpu::InterlockMode::atomics
                {
                    // GL has no subpass loads; other resolves use blits and this
                    // unsupported combination would assert in DrawShader.
                    return true;
                }
                queuePipelineIfNotFound(
                    context,
                    &StandardPipelineProps {
                        drawType,
                        shaderFeatures,
                        interlockMode,
                        shaderMiscFlags,
                        #[cfg(feature = "with-rive-tools")]
                        synthesizedFailureType: gpu::SynthesizedFailureType::none,
                    },
                );
                true
            },
        );
    });
    true
}

fn clearPipelineCache(context: &mut RenderContextGLImpl) {
    let manager = &mut context.m_pipelineManager.base;
    manager.m_jobQueue.clear();
    assert_eq!(manager.m_activePipelineCreationCount, 0);
    manager.m_completedJobs.clear();
    manager.m_pipelines.clear();
    manager.m_fragmentShaderMap.clear();
    manager.m_vertexShaderMap.clear();
}

unsafe fn glBufferId(bufferRing: *mut BufferRing) -> GLuint {
    assert!(!bufferRing.is_null());
    unsafe { (*bufferRing.cast::<BufferRingGLImpl>()).bufferID() }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CallType {
    UnnormalizedFloat,
    NormalizedFloat,
    Int,
}
struct GLVertexElementFormat {
    componentType: GLenum,
    componentCount: GLint,
    callType: CallType,
}
fn getGLVertexElementFormat(format: gpu::VertexElementFormat) -> GLVertexElementFormat {
    let (componentType, componentCount, callType) = match format {
        gpu::VertexElementFormat::float1 => (GL_FLOAT, 1, CallType::UnnormalizedFloat),
        gpu::VertexElementFormat::float2 => (GL_FLOAT, 2, CallType::UnnormalizedFloat),
        gpu::VertexElementFormat::float3 => (GL_FLOAT, 3, CallType::UnnormalizedFloat),
        gpu::VertexElementFormat::float4 => (GL_FLOAT, 4, CallType::UnnormalizedFloat),
        gpu::VertexElementFormat::uint8x4 => (GL_UNSIGNED_BYTE, 4, CallType::Int),
        gpu::VertexElementFormat::sint8x4 => (GL_BYTE, 4, CallType::Int),
        gpu::VertexElementFormat::unorm8x4 => (GL_UNSIGNED_BYTE, 4, CallType::NormalizedFloat),
        gpu::VertexElementFormat::snorm8x4 => (GL_BYTE, 4, CallType::NormalizedFloat),
        gpu::VertexElementFormat::uint16x2 => (GL_UNSIGNED_SHORT, 2, CallType::Int),
        gpu::VertexElementFormat::sint16x2 => (GL_SHORT, 2, CallType::Int),
        gpu::VertexElementFormat::unorm16x2 => (GL_UNSIGNED_SHORT, 2, CallType::NormalizedFloat),
        gpu::VertexElementFormat::snorm16x2 => (GL_SHORT, 2, CallType::NormalizedFloat),
        gpu::VertexElementFormat::uint16x4 => (GL_UNSIGNED_SHORT, 4, CallType::Int),
        gpu::VertexElementFormat::sint16x4 => (GL_SHORT, 4, CallType::Int),
        gpu::VertexElementFormat::float16x2 => (GL_HALF_FLOAT, 2, CallType::UnnormalizedFloat),
        gpu::VertexElementFormat::float16x4 => (GL_HALF_FLOAT, 4, CallType::UnnormalizedFloat),
        gpu::VertexElementFormat::uint32 => (GL_UNSIGNED_INT, 1, CallType::Int),
    };
    GLVertexElementFormat {
        componentType,
        componentCount,
        callType,
    }
}
fn setInstanceAttribs(baseByteOffset: usize, stride: GLsizei, attributes: &[gpu::VertexAttribute]) {
    for attr in attributes {
        let fmt = getGLVertexElementFormat(attr.format);
        let offset = u32::try_from(baseByteOffset + attr.byteOffset as usize)
            .expect("WebGL vertex attribute offset fits u32");
        if fmt.callType == CallType::Int {
            recordGLCommand(GLCommand::VertexAttribIPointer {
                index: attr.attributeIndex,
                size: fmt.componentCount,
                type_: fmt.componentType,
                stride,
                offset,
            });
        } else {
            recordGLCommand(GLCommand::VertexAttribPointer {
                index: attr.attributeIndex,
                size: fmt.componentCount,
                type_: fmt.componentType,
                normalized: if fmt.callType == CallType::NormalizedFloat {
                    GL_TRUE
                } else {
                    GL_FALSE
                },
                stride,
                offset,
            });
        }
    }
}

unsafe fn bindStorageBuffer(
    capabilities: &GLCapabilities,
    bufferRing: *mut BufferRing,
    bindingIdx: GLuint,
    bindingSizeInBytes: usize,
    offsetInBytes: usize,
    polyfillTextureSlot: usize,
    reallocatePolyfillTexture: bool,
) {
    assert!(!bufferRing.is_null());
    assert_ne!(bindingSizeInBytes, 0);
    if capabilities.ARB_shader_storage_buffer_object() {
        unsafe {
            (&*bufferRing.cast::<StorageBufferRingGLImpl>()).bindToRenderContext(
                bindingIdx,
                bindingSizeInBytes,
                offsetInBytes,
            )
        };
    } else {
        unsafe {
            (&mut *bufferRing.cast::<TexelBufferRingWebGL>()).bindToRenderContext(
                bindingIdx,
                bindingSizeInBytes,
                offsetInBytes,
                polyfillTextureSlot,
                reallocatePolyfillTexture,
            )
        };
    }
}

unsafe fn renderTargetGL<'a>(
    target: core::ptr::NonNull<RenderTarget>,
    execution: &GLExecutionStamp,
) -> &'a mut dyn RenderTargetGLApi {
    let targetBase = unsafe { target.as_ref() };
    assert!(
        targetBase
            .belongs_to_owner_thread_execution(execution.domain().key(), execution.generation(),),
        "RenderContextGLImpl received a non-GL, stale, or foreign render target"
    );
    let base = target.as_ptr().cast::<RenderTargetGL>();
    if unsafe { (&*base).canRTTICastTo(TEXTURE_RENDER_TARGET_GL_LITE_RTTI_TYPE_ID) } {
        unsafe { &mut *base.cast::<TextureRenderTargetGL>() }
    } else if unsafe { (&*base).canRTTICastTo(FRAMEBUFFER_RENDER_TARGET_GL_LITE_RTTI_TYPE_ID) } {
        unsafe { &mut *base.cast::<FramebufferRenderTargetGL>() }
    } else {
        panic!("RenderContextGLImpl received non-GL render target type")
    }
}

pub(crate) unsafe fn withRenderTargetGL<R>(
    target: core::ptr::NonNull<RenderTarget>,
    execution: &GLExecutionStamp,
    callback: impl FnOnce(&mut dyn RenderTargetGLApi) -> R,
) -> R {
    callback(unsafe { renderTargetGL(target, execution) })
}

unsafe fn textureGL<'a>(
    texture: core::ptr::NonNull<gpu::Texture>,
    execution: &GLExecutionStamp,
) -> &'a TextureGLImpl {
    let textureBase = unsafe { texture.as_ref() };
    assert!(
        textureBase
            .belongs_to_owner_thread_execution(execution.domain().key(), execution.generation(),),
        "RenderContextGLImpl received a non-GL, stale, or foreign texture"
    );
    unsafe { &*texture.as_ptr().cast::<TextureGLImpl>() }
}

/// Temporarily moves the final PLS owner out of `RenderContextGLImpl` while
/// source virtual callbacks receive the complete mutable context. The C++
/// object model permits that callback shape; keeping a Rust borrow into
/// `m_plsImpl` at the same time would alias the whole-context borrow.
struct DetachedPixelLocalStorage<'a> {
    context: &'a mut RenderContextGLImpl,
    value: Option<Box<dyn PixelLocalStorageImpl>>,
}

impl<'a> DetachedPixelLocalStorage<'a> {
    fn take(context: &'a mut RenderContextGLImpl) -> Self {
        let value = context.m_plsImpl.take();
        Self { context, value }
    }

    fn call<R>(
        &mut self,
        message: &str,
        callback: impl FnOnce(&mut dyn PixelLocalStorageImpl, &mut RenderContextGLImpl) -> R,
    ) -> R {
        let Self { context, value } = self;
        callback(value.as_deref_mut().expect(message), context)
    }
}

impl Drop for DetachedPixelLocalStorage<'_> {
    fn drop(&mut self) {
        assert!(
            self.context.m_plsImpl.is_none(),
            "detached PLS slot must stay empty during source callbacks"
        );
        *self.context.m_plsImpl = self.value.take();
    }
}

fn withDetachedPixelLocalStorage<R>(
    context: &mut RenderContextGLImpl,
    message: &str,
    callback: impl FnOnce(&mut dyn PixelLocalStorageImpl, &mut RenderContextGLImpl) -> R,
) -> R {
    let mut detached = DetachedPixelLocalStorage::take(context);
    detached.call(message, callback)
}

pub(crate) fn unpackColorToRGBA32FPremul(color: u32) -> [f32; 4] {
    let alpha = ((color >> 24) & 0xff) as f32 * (1.0 / 255.0);
    [
        ((color >> 16) & 0xff) as f32 * (1.0 / 255.0) * alpha,
        ((color >> 8) & 0xff) as f32 * (1.0 / 255.0) * alpha,
        (color & 0xff) as f32 * (1.0 / 255.0) * alpha,
        alpha,
    ]
}

fn drawIndexedInstancedNoInstancedAttribs(
    context: &mut RenderContextGLImpl,
    primitiveTopology: GLenum,
    indexCount: u32,
    baseIndex: u32,
    instanceCount: u32,
    baseInstance: u32,
    baseInstanceUniformLocation: GLint,
    flushInjector: &mut GLFlushInjector,
) {
    assert_eq!(
        context
            .m_capabilities
            .ANGLE_base_vertex_base_instance_shader_builtin(),
        baseInstanceUniformLocation < 0
    );
    let indexOffset = baseIndex
        .checked_mul(std::mem::size_of::<u16>() as u32)
        .expect("index byte offset fits u32");
    for chunk in RangeChunker::new(
        instanceCount,
        baseInstance,
        context.m_capabilities.maxSupportedInstancesPerFlush,
    ) {
        let (chunkInstanceCount, chunkBaseInstance) = (chunk.count, chunk.first);
        flushInjector.flushBeforeInstancedDrawIfNeeded(chunkInstanceCount);
        // The admitted RIVE_WEBGL branch deliberately excludes the native
        // EXT base-instance draw and supplies gl_BaseInstance by uniform.
        recordGLCommand(GLCommand::Uniform1iLocation {
            location: baseInstanceUniformLocation,
            value: chunkBaseInstance as GLint,
        });
        recordGLCommand(GLCommand::DrawElementsInstanced {
            mode: primitiveTopology,
            count: indexCount,
            type_: GL_UNSIGNED_SHORT,
            offset: indexOffset,
            instanceCount: chunkInstanceCount,
        });
    }
}

pub(crate) fn blitTextureToFramebufferAsDraw(
    context: &mut RenderContextGLImpl,
    textureID: GLuint,
    bounds: &gpu::IAABB,
    renderTargetHeight: u32,
    bottomUp: bool,
) {
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        if context.m_blitAsDrawProgram.id() == 0 {
            let sources = [
                GLSL_CONSTANTS,
                GLSL_FLUSH_UNIFORMS,
                GLSL_COMMON,
                GLSL_BLIT_TEXTURE_AS_DRAW,
            ];
            context.m_blitAsDrawProgram.moveAssign(Program::new());
            context.m_blitAsDrawProgram.compileAndAttachShaderParts(
                GL_VERTEX_SHADER,
                &[],
                &sources,
                &context.m_capabilities,
            );
            context.m_blitAsDrawProgram.compileAndAttachShaderParts(
                GL_FRAGMENT_SHADER,
                &[],
                &sources,
                &context.m_capabilities,
            );
            context.m_blitAsDrawProgram.link();
            context
                .m_state
                .borrow_mut()
                .bindProgram(context.m_blitAsDrawProgram.id());
            glutils::Uniform1iByName(context.m_blitAsDrawProgram.id(), GLSL_sourceTexture, 0);
        }
        let mut state = context.m_state.borrow_mut();
        state.setPipelineState(&gpu::COLOR_ONLY_PIPELINE_STATE, ScissorAction::ignore);
        state.setScissor(*bounds, renderTargetHeight, bottomUp);
        state.bindProgram(context.m_blitAsDrawProgram.id());
        state.bindVAO(context.m_emptyVAO.id());
        drop(state);
        recordGLCommand(GLCommand::ActiveTexture(GL_TEXTURE0));
        recordGLCommand(GLCommand::BindTexture(GL_TEXTURE_2D, textureID));
        recordGLCommand(GLCommand::DrawArrays {
            mode: GL_TRIANGLE_STRIP,
            first: 0,
            count: 4,
        });
    });
}

#[cfg(feature = "with-rive-tools")]
pub(crate) fn testingOnly_resetFeatherAtlasDesiredRenderType(
    context: &mut RenderContextGLImpl,
    owningRenderContext: &mut RenderContext,
    desiredRenderType: FeatherAtlasRenderType,
) -> FeatherAtlasRenderType {
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        owningRenderContext.releaseResources();
        assert_eq!(context.m_featherAtlasRenderTexture.id(), 0);
        assert_eq!(context.m_featherAtlasTexture.id(), 0);
        assert_eq!(context.m_featherAtlasRenderFBO.id(), 0);
        assert_eq!(context.m_featherAtlasResolveFBO.id(), 0);

        context.m_featherAtlasVertexShader.reset(0);
        context
            .m_featherAtlasFillProgram
            .m_program
            .moveAssign(Program::Zero());
        context
            .m_featherAtlasFillProgram
            .m_baseInstanceUniformLocation = -1;
        context
            .m_featherAtlasStrokeProgram
            .m_program
            .moveAssign(Program::Zero());
        context
            .m_featherAtlasStrokeProgram
            .m_baseInstanceUniformLocation = -1;
        context.m_featherAtlasResolveVertexShader.reset(0);
        context
            .m_featherAtlasClearProgram
            .moveAssign(Program::Zero());
        context
            .m_featherAtlasResolveProgram
            .moveAssign(Program::Zero());
        clearPipelineCache(context);

        let previous = context.m_featherAtlasRenderType;
        context.m_featherAtlasRenderType =
            selectFeatherAtlasRenderType(&context.m_capabilities, desiredRenderType);
        previous
    })
}

#[cfg(feature = "with-rive-tools")]
pub(crate) fn testingOnly_setBlendAdvancedCoherentKHRSupported(
    context: &mut RenderContextGLImpl,
    supported: bool,
) -> bool {
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        let previous = context
            .m_capabilities
            .KHR_blend_equation_advanced_coherent();
        assert_eq!(
            previous,
            context
                .base
                .base
                .m_platformFeatures
                .supportsBlendAdvancedCoherentKHR
        );
        context
            .m_capabilities
            .setKHR_blend_equation_advanced_coherent(supported);
        context
            .base
            .base
            .m_platformFeatures
            .supportsBlendAdvancedCoherentKHR = supported;
        clearPipelineCache(context);
        previous
    })
}

#[cfg(feature = "with-rive-tools")]
pub(crate) fn testingOnly_setBlendAdvancedKHRSupported(
    context: &mut RenderContextGLImpl,
    supported: bool,
) -> bool {
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| {
        let previous = context.m_capabilities.KHR_blend_equation_advanced();
        assert_eq!(
            previous,
            context
                .base
                .base
                .m_platformFeatures
                .supportsBlendAdvancedKHR
        );
        context
            .m_capabilities
            .setKHR_blend_equation_advanced(supported);
        context
            .base
            .base
            .m_platformFeatures
            .supportsBlendAdvancedKHR = supported;
        clearPipelineCache(context);
        previous
    })
}

pub(crate) unsafe fn preBeginFrame(
    context: &mut RenderContextGLImpl,
    renderContext: *mut RenderContext,
) {
    if !context.m_testForAdvancedBlendError {
        return;
    }
    assert!(!renderContext.is_null());
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| unsafe {
        // Set before the nested beginFrame call so this exact one-shot test
        // cannot recursively invoke itself.
        context.m_testForAdvancedBlendError = false;
        const RT_WIDTH: u32 = 4;
        const RT_HEIGHT: u32 = 4;
        const RT_CLEAR_COLOR: u32 = 0x8000ffff;
        let frame = FrameDescriptor {
            renderTargetWidth: RT_WIDTH,
            renderTargetHeight: RT_HEIGHT,
            clearColor: RT_CLEAR_COLOR,
            ..FrameDescriptor::default()
        };

        let texture = GLTexture::new();
        recordGLCommand(GLCommand::ActiveTexture(GL_TEXTURE0));
        recordGLCommand(GLCommand::BindTexture(GL_TEXTURE_2D, texture.id()));
        recordGLCommand(GLCommand::TexStorage2D {
            target: GL_TEXTURE_2D,
            levels: 1,
            internal_format: GL_RGBA8,
            width: RT_WIDTH,
            height: RT_HEIGHT,
        });
        let mut target = TextureRenderTargetGL::new(RT_WIDTH, RT_HEIGHT, execution.clone());
        target.assertSameExecution(&execution);
        target.setTargetTexture(texture.id());

        let renderContext = &mut *renderContext;
        renderContext.beginFrameExecutable(&frame);
        let mut renderer = RiveRenderer::new(renderContext);
        const RT_QUAD_FILL_COLOR: u32 = 0x80404000;
        let paint = renderContext.makeRenderPaint();
        let paintImpl = &mut *paint.get().cast::<RiveRenderPaint>();
        paintImpl.style(nux_render_api::RenderPaintStyle::Fill);
        paintImpl.color(RT_QUAD_FILL_COLOR);
        paintImpl.blendMode(nux_render_api::BlendMode::ColorBurn);

        let path = renderContext.makeEmptyRenderPath();
        let pathImpl = &mut *path.get().cast::<RiveRenderPath>();
        RenderPathContract::fillRule(pathImpl, nux_render_api::FillRule::Clockwise);
        RenderPathContract::moveTo(pathImpl, -1.0, -1.0);
        RenderPathContract::lineTo(pathImpl, (RT_WIDTH + 1) as f32, -1.0);
        RenderPathContract::lineTo(pathImpl, (RT_WIDTH + 1) as f32, (RT_HEIGHT + 1) as f32);
        RenderPathContract::lineTo(pathImpl, -1.0, (RT_HEIGHT + 1) as f32);
        renderer.drawPath(path.get(), paint.get());

        renderContext.flushExecutable(&FlushResources {
            renderTarget: (&mut *target.base.base) as *mut RenderTarget,
            ..FlushResources::default()
        });
        target.bindDestinationFramebuffer(GL_READ_FRAMEBUFFER);
        let pixel = execution.domain().readPixelsRGBA8(1, 1, 1, 1);
        assert_eq!(pixel.len(), 4);
        const EXPECTED_COLOR: [u8; 4] = [0x10, 0x90, 0x80, 0xc0];
        let maxDiff = (0..3)
            .map(|index| (pixel[index] as i32 - EXPECTED_COLOR[index] as i32).abs())
            .max()
            .unwrap();
        if maxDiff > 40 {
            context
                .m_capabilities
                .setKHR_blend_equation_advanced_coherent(false);
            context.m_capabilities.setKHR_blend_equation_advanced(false);
            context
                .base
                .base
                .m_platformFeatures
                .supportsBlendAdvancedCoherentKHR = false;
            context
                .base
                .base
                .m_platformFeatures
                .supportsBlendAdvancedKHR = false;
            clearPipelineCache(context);
        }
    });
}

pub(crate) unsafe fn flush(context: &mut RenderContextGLImpl, desc: &gpu::FlushDescriptor) {
    let execution = (&*context.rust_execution).clone();
    execution.withCurrent(|| unsafe {
        assert_ne!(desc.interlockMode, gpu::InterlockMode::clockwiseAtomic);
        let renderTargetHandle = desc
            .renderTarget
            .expect("RenderContextGLImpl flush requires a render target");
        renderTargetGL(renderTargetHandle, &execution)
            .base()
            .assertSameExecution(&execution);

        super::gl_utils_impl::ReclaimAbandonedNames();

        recordGLCommand(GLCommand::BindBufferRange {
            target: GL_UNIFORM_BUFFER,
            index: FLUSH_UNIFORM_BUFFER_IDX,
            buffer: glBufferId(context.base.flushUniformBufferRing()),
            offset: u32::try_from(desc.flushUniformDataOffsetInBytes)
                .expect("flush uniform offset fits WebGL"),
            size: u32::try_from(std::mem::size_of::<gpu::FlushUniforms>())
                .expect("FlushUniforms size fits WebGL"),
        });

        let fencePolyfilledBufferTextures = context.m_capabilities.avoidTexSubImage2DOnInFlightTextures
            && !context.m_capabilities.ARB_shader_storage_buffer_object();
        let mut polyfillBufferTextureSlot = 0;
        let mut reallocatePolyfillBufferTextures = false;
        if fencePolyfilledBufferTextures {
            polyfillBufferTextureSlot = context.m_polyfillBufferTextureIdx;
            reallocatePolyfillBufferTextures = !context.m_polyfillBufferTextureFences[polyfillBufferTextureSlot].poll();
        }

        if desc.pathCount > 0 {
            bindStorageBuffer(
                &context.m_capabilities,
                context.base.pathBufferRing(),
                PATH_BUFFER_IDX,
                desc.pathCount as usize * std::mem::size_of::<gpu::PathData>(),
                desc.firstPath * std::mem::size_of::<gpu::PathData>(),
                polyfillBufferTextureSlot,
                reallocatePolyfillBufferTextures,
            );
            bindStorageBuffer(
                &context.m_capabilities,
                context.base.paintAuxBufferRing(),
                PAINT_AUX_BUFFER_IDX,
                desc.pathCount as usize * std::mem::size_of::<gpu::PaintAuxData>(),
                desc.firstPaintAux * std::mem::size_of::<gpu::PaintAuxData>(),
                polyfillBufferTextureSlot,
                reallocatePolyfillBufferTextures,
            );
        }
        if desc.contourCount > 0 {
            bindStorageBuffer(
                &context.m_capabilities,
                context.base.contourBufferRing(),
                CONTOUR_BUFFER_IDX,
                desc.contourCount as usize * std::mem::size_of::<gpu::ContourData>(),
                desc.firstContour * std::mem::size_of::<gpu::ContourData>(),
                polyfillBufferTextureSlot,
                reallocatePolyfillBufferTextures,
            );
        }

        let mut flushInjector = GLFlushInjector::new(&context.m_capabilities);

        if desc.gradSpanCount > 0 {
            if context.m_capabilities.isPowerVR() {
                recordGLCommand(GLCommand::ActiveTexture(GL_TEXTURE0 + GRAD_TEXTURE_IDX));
                recordGLCommand(GLCommand::TexSubImage2D {
                    target: GL_TEXTURE_2D,
                    level: 0,
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                    format: GL_RGBA,
                    type_: GL_UNSIGNED_BYTE,
                    data: 0u32.to_ne_bytes().to_vec(),
                });
            }
            let mut state = context.m_state.borrow_mut();
            state.bindProgram(context.m_colorRampProgram.id());
            recordGLCommand(GLCommand::BindFramebuffer(
                GL_FRAMEBUFFER,
                context.m_colorRampFBO.id(),
            ));
            recordGLCommand(GLCommand::Viewport(
                0,
                0,
                gpu::kGradTextureWidth as i32,
                desc.gradDataHeight as i32,
            ));
            state.setPipelineState(&gpu::COLOR_ONLY_PIPELINE_STATE, ScissorAction::disable);
            state.bindBuffer(GL_ARRAY_BUFFER, glBufferId(context.base.gradSpanBufferRing()));
            state.bindVAO(context.m_colorRampVAO.id());
            drop(state);
            recordGLCommand(GLCommand::InvalidateFramebuffer {
                target: GL_FRAMEBUFFER,
                attachments: vec![GL_COLOR_ATTACHMENT0],
            });
            for chunk in RangeChunker::new(
                desc.gradSpanCount,
                u32::try_from(desc.firstGradSpan).expect("gradient span base fits u32"),
                context.m_capabilities.maxSupportedInstancesPerFlush,
            ) {
                let (chunkCount, chunkBase) = (chunk.count, chunk.first);
                recordGLCommand(GLCommand::VertexAttribIPointer {
                    index: 0,
                    size: 4,
                    type_: GL_UNSIGNED_INT,
                    stride: 0,
                    offset: chunkBase
                        .checked_mul(std::mem::size_of::<gpu::GradientSpan>() as u32)
                        .expect("gradient span offset fits u32"),
                });
                flushInjector.flushBeforeInstancedDrawIfNeeded(chunkCount);
                recordGLCommand(GLCommand::DrawArraysInstanced {
                    mode: GL_TRIANGLE_STRIP,
                    first: 0,
                    count: gpu::GRAD_SPAN_TRI_STRIP_VERTEX_COUNT,
                    instanceCount: chunkCount,
                });
            }
        }

        if desc.tessVertexSpanCount > 0 {
            let mut state = context.m_state.borrow_mut();
            state.bindProgram(context.m_tessellateProgram.id());
            recordGLCommand(GLCommand::BindFramebuffer(
                GL_FRAMEBUFFER,
                context.m_tessellateFBO.id(),
            ));
            recordGLCommand(GLCommand::Viewport(
                0,
                0,
                gpu::kTessTextureWidth as i32,
                desc.tessDataHeight as i32,
            ));
            state.setPipelineState(&gpu::COLOR_ONLY_PIPELINE_STATE, ScissorAction::disable);
            state.bindBuffer(GL_ARRAY_BUFFER, glBufferId(context.base.tessSpanBufferRing()));
            state.bindVAO(context.m_tessellateVAO.id());
            drop(state);
            recordGLCommand(GLCommand::InvalidateFramebuffer {
                target: GL_FRAMEBUFFER,
                attachments: vec![GL_COLOR_ATTACHMENT0],
            });
            for chunk in RangeChunker::new(
                desc.tessVertexSpanCount,
                u32::try_from(desc.firstTessVertexSpan).expect("tess span base fits u32"),
                context.m_capabilities.maxSupportedInstancesPerFlush,
            ) {
                let (chunkCount, chunkBase) = (chunk.count, chunk.first);
                let spanOffset = chunkBase as usize * std::mem::size_of::<gpu::TessVertexSpan>();
                for index in 0..3 {
                    recordGLCommand(GLCommand::VertexAttribPointer {
                        index,
                        size: 4,
                        type_: GL_FLOAT,
                        normalized: GL_FALSE,
                        stride: std::mem::size_of::<gpu::TessVertexSpan>() as GLsizei,
                        offset: u32::try_from(spanOffset + index as usize * 4 * 4)
                            .expect("tess span attribute offset fits u32"),
                    });
                }
                recordGLCommand(GLCommand::VertexAttribIPointer {
                    index: 3,
                    size: 4,
                    type_: GL_UNSIGNED_INT,
                    stride: std::mem::size_of::<gpu::TessVertexSpan>() as GLsizei,
                    offset: u32::try_from(
                        spanOffset + std::mem::offset_of!(gpu::TessVertexSpan, x0x1),
                    )
                    .expect("tess span integer attribute offset fits u32"),
                });
                flushInjector.flushBeforeInstancedDrawIfNeeded(chunkCount);
                recordGLCommand(GLCommand::DrawElementsInstanced {
                    mode: GL_TRIANGLES,
                    count: gpu::kTessSpanIndices.len() as u32,
                    type_: GL_UNSIGNED_SHORT,
                    offset: 0,
                    instanceCount: chunkCount,
                });
            }
        }

        if desc.featherAtlasFillBatchCount | desc.featherAtlasStrokeBatchCount != 0 {
            context.m_state.borrow_mut().setPipelineState(
                &gpu::COLOR_ONLY_PIPELINE_STATE,
                ScissorAction::ignore,
            );
            recordGLCommand(GLCommand::BindFramebuffer(
                GL_FRAMEBUFFER,
                context.m_featherAtlasRenderFBO.id(),
            ));
            recordGLCommand(GLCommand::Viewport(
                0,
                0,
                desc.featherAtlasContentWidth as i32,
                desc.featherAtlasContentHeight as i32,
            ));
            context.m_state.borrow_mut().setScissorRaw(
                0,
                0,
                desc.featherAtlasContentWidth as u32,
                desc.featherAtlasContentHeight as u32,
            );
            recordGLCommand(GLCommand::FrontFace(GL_CCW));

            match context.m_featherAtlasRenderType {
                FeatherAtlasRenderType::r16f
                | FeatherAtlasRenderType::r32f
                | FeatherAtlasRenderType::rgba8 => {
                    recordGLCommand(GLCommand::ClearBufferFloat {
                        buffer: GL_COLOR,
                        drawbuffer: 0,
                        values: [0.0; 4],
                        value_count: 4,
                    });
                }
                FeatherAtlasRenderType::r32uiFramebufferFetch => {
                    recordGLCommand(GLCommand::ClearBufferUInt {
                        buffer: GL_COLOR,
                        drawbuffer: 1,
                        values: [0; 4],
                        value_count: 4,
                    });
                }
                FeatherAtlasRenderType::r32uiPixelLocalStorageANGLE => {
                    recordGLCommand(GLCommand::BeginPixelLocalStorageANGLE {
                        load_ops: vec![GL_LOAD_OP_ZERO_ANGLE],
                    });
                }
                FeatherAtlasRenderType::r8PixelLocalStorageEXT
                | FeatherAtlasRenderType::r32iAtomicTexture => {
                    panic!("feather atlas mode is excluded by RIVE_WEBGL")
                }
            }

            context.m_state.borrow_mut().bindVAO(context.m_drawVAO.id());
            if desc.featherAtlasFillBatchCount != 0 {
                context.m_state.borrow_mut().setPipelineState(
                    &context.m_featherAtlasFillPipelineState,
                    ScissorAction::ignore,
                );
                context
                    .m_state
                    .borrow_mut()
                    .bindProgram(context.m_featherAtlasFillProgram.id());
                let batches = std::slice::from_raw_parts(
                    desc.featherAtlasFillBatches
                        .expect("fill atlas batches accompany nonzero count")
                        .as_ptr(),
                    desc.featherAtlasFillBatchCount,
                );
                for batch in batches {
                    context.m_state.borrow_mut().setScissorRaw(
                        batch.scissor.left as u32,
                        batch.scissor.top as u32,
                        (batch.scissor.right - batch.scissor.left) as u32,
                        (batch.scissor.bottom - batch.scissor.top) as u32,
                    );
                    drawIndexedInstancedNoInstancedAttribs(
                        context,
                        GL_TRIANGLES,
                        gpu::kMidpointFanCenterAAPatchIndexCount,
                        gpu::kMidpointFanCenterAAPatchBaseIndex,
                        batch.patchCount,
                        batch.basePatch,
                        context
                            .m_featherAtlasFillProgram
                            .baseInstanceUniformLocation(),
                        &mut flushInjector,
                    );
                }
            }

            if desc.featherAtlasStrokeBatchCount != 0 {
                context.m_state.borrow_mut().setPipelineState(
                    &context.m_featherAtlasStrokePipelineState,
                    ScissorAction::ignore,
                );
                context
                    .m_state
                    .borrow_mut()
                    .bindProgram(context.m_featherAtlasStrokeProgram.id());
                let batches = std::slice::from_raw_parts(
                    desc.featherAtlasStrokeBatches
                        .expect("stroke atlas batches accompany nonzero count")
                        .as_ptr(),
                    desc.featherAtlasStrokeBatchCount,
                );
                for batch in batches {
                    context.m_state.borrow_mut().setScissorRaw(
                        batch.scissor.left as u32,
                        batch.scissor.top as u32,
                        (batch.scissor.right - batch.scissor.left) as u32,
                        (batch.scissor.bottom - batch.scissor.top) as u32,
                    );
                    drawIndexedInstancedNoInstancedAttribs(
                        context,
                        GL_TRIANGLES,
                        gpu::kMidpointFanPatchBorderIndexCount,
                        gpu::kMidpointFanPatchBaseIndex,
                        batch.patchCount,
                        batch.basePatch,
                        context
                            .m_featherAtlasStrokeProgram
                            .baseInstanceUniformLocation(),
                        &mut flushInjector,
                    );
                }
            }

            if context.m_featherAtlasResolveProgram.id() != 0 {
                if context.m_featherAtlasResolveFBO.id() != 0 {
                    recordGLCommand(GLCommand::BindFramebuffer(
                        GL_FRAMEBUFFER,
                        context.m_featherAtlasResolveFBO.id(),
                    ));
                }
                if context.m_featherAtlasRenderType == FeatherAtlasRenderType::rgba8 {
                    recordGLCommand(GLCommand::ActiveTexture(GL_TEXTURE0));
                    recordGLCommand(GLCommand::BindTexture(
                        GL_TEXTURE_2D,
                        context.m_featherAtlasRenderTexture.id(),
                    ));
                }
                let mut state = context.m_state.borrow_mut();
                state.bindProgram(context.m_featherAtlasResolveProgram.id());
                state.bindVAO(context.m_featherAtlasResolveVAO.id());
                state.setCullFace(GL_NONE);
                state.setScissorRaw(
                    0,
                    0,
                    desc.featherAtlasContentWidth as u32,
                    desc.featherAtlasContentHeight as u32,
                );
                state.disableBlending();
                state.setWriteMasks(true, false, 0);
                drop(state);
                recordGLCommand(GLCommand::DrawArrays {
                    mode: GL_TRIANGLES,
                    first: 0,
                    count: 3,
                });
            }

            match context.m_featherAtlasRenderType {
                FeatherAtlasRenderType::r16f | FeatherAtlasRenderType::r32f => {
                    if context.m_featherAtlasResolveFBO.id() != 0 {
                        recordGLCommand(GLCommand::BindFramebuffer(
                            GL_DRAW_FRAMEBUFFER,
                            context.m_featherAtlasResolveFBO.id(),
                        ));
                        context.m_state.borrow_mut().disableScissor();
                        let width = desc.featherAtlasContentWidth as i32;
                        let height = desc.featherAtlasContentHeight as i32;
                        recordGLCommand(GLCommand::BlitFramebuffer(
                            [0, 0, width, height, 0, 0, width, height],
                            GL_COLOR_BUFFER_BIT,
                            GL_NEAREST,
                        ));
                    }
                }
                FeatherAtlasRenderType::r32uiFramebufferFetch => {
                    recordGLCommand(GLCommand::InvalidateFramebuffer {
                        target: GL_FRAMEBUFFER,
                        attachments: vec![GL_COLOR_ATTACHMENT0],
                    });
                }
                FeatherAtlasRenderType::r32uiPixelLocalStorageANGLE => {
                    recordGLCommand(GLCommand::EndPixelLocalStorageANGLE {
                        store_ops: vec![GL_DONT_CARE],
                    });
                }
                FeatherAtlasRenderType::rgba8 => {}
                FeatherAtlasRenderType::r8PixelLocalStorageEXT
                | FeatherAtlasRenderType::r32iAtomicTexture => {
                    panic!("feather atlas mode is excluded by RIVE_WEBGL")
                }
            }
            recordGLCommand(GLCommand::FrontFace(GL_CW));
        }

        if desc.hasTriangleVertices {
            let mut state = context.m_state.borrow_mut();
            state.bindVAO(context.m_trianglesVAO.id());
            state.bindBuffer(GL_ARRAY_BUFFER, glBufferId(context.base.triangleBufferRing()));
            drop(state);
            recordGLCommand(GLCommand::VertexAttribPointer {
                index: 0,
                size: 3,
                type_: GL_FLOAT,
                normalized: GL_FALSE,
                stride: 0,
                offset: 0,
            });
        }

        let targetWidth = renderTargetGL(renderTargetHandle, &execution)
            .base()
            .width();
        let targetHeight = renderTargetGL(renderTargetHandle, &execution)
            .base()
            .height();
        recordGLCommand(GLCommand::Viewport(
            0,
            0,
            targetWidth as i32,
            targetHeight as i32,
        ));
        if context.m_capabilities.ANGLE_polygon_mode() && desc.wireframe {
            recordGLCommand(GLCommand::PolygonModeANGLE {
                face: GL_FRONT_AND_BACK,
                mode: GL_LINE_ANGLE,
            });
        }
        let mut msaaResolveAction = MSAAResolveAction::none;
        let mut msaaDepthStencilColor = [GL_NONE; 3];
        let mut clipPlanesEnabled = false;
        if desc.interlockMode != gpu::InterlockMode::depthStencil {
            assert_eq!(desc.msaaSampleCount, 0);
            withDetachedPixelLocalStorage(
                context,
                "non-MSAA GL flush requires final PLS implementation",
                |pls, context| pls.activatePixelLocalStorage(context, desc),
            );
            if desc.interlockMode == gpu::InterlockMode::atomics {
                withDetachedPixelLocalStorage(
                    context,
                    "atomic mode requires final PLS implementation",
                    |pls, context| pls.ensureRasterOrderingEnabled(context, desc, false),
                );
            }
        } else {
            assert!(desc.msaaSampleCount > 0);
            let preserve = desc.colorLoadAction == gpu::LoadAction::preserveRenderTarget;
            let mut isFBO0 = false;
            msaaResolveAction = renderTargetGL(renderTargetHandle, &execution)
                .bindFramebufferForDepthStencilMode(
                    context,
                    desc.msaaSampleCount as i32,
                    preserve.then_some(&desc.renderTargetUpdateBounds),
                    Some(&mut isFBO0),
                );
            msaaDepthStencilColor = if isFBO0 {
                [GL_DEPTH, GL_STENCIL, GL_COLOR]
            } else {
                [GL_DEPTH_ATTACHMENT, GL_STENCIL_ATTACHMENT, GL_COLOR_ATTACHMENT0]
            };
            recordGLCommand(GLCommand::InvalidateFramebuffer {
                target: GL_FRAMEBUFFER,
                attachments: msaaDepthStencilColor[..if preserve { 2 } else { 3 }].to_vec(),
            });
            let mut buffers = GL_STENCIL_BUFFER_BIT | GL_DEPTH_BUFFER_BIT;
            if desc.colorLoadAction == gpu::LoadAction::clear {
                let clear = unpackColorToRGBA32FPremul(desc.colorClearValue);
                recordGLCommand(GLCommand::ClearColor(clear[0], clear[1], clear[2], clear[3]));
                buffers |= GL_COLOR_BUFFER_BIT;
            }
            context
                .m_state
                .borrow_mut()
                .setPipelineState(&gpu::GL_DEFAULT_PIPELINE_STATE, ScissorAction::disable);
            recordGLCommand(GLCommand::Clear(buffers));

            if hasShaderFeature(
                desc.combinedShaderFeatures,
                gpu::ShaderFeatures::ENABLE_ADVANCED_BLEND,
            ) {
                if context.m_capabilities.KHR_blend_equation_advanced_coherent() {
                    recordGLCommand(GLCommand::Enable(GL_BLEND_ADVANCED_COHERENT_KHR));
                } else {
                    let texture = renderTargetGL(renderTargetHandle, &execution)
                        .baseMut()
                        .dstColorTexture();
                    recordGLCommand(GLCommand::ActiveTexture(
                        GL_TEXTURE0 + DST_COLOR_TEXTURE_IDX,
                    ));
                    recordGLCommand(GLCommand::BindTexture(GL_TEXTURE_2D, texture));
                }
            }
        }

        let targetBottomUp = renderTargetGL(renderTargetHandle, &execution).bottomUp();
        let fullUpdateScissorRect = desc
            .renderTargetUpdateBounds
            .lossless_numeric_cast::<u16>()
            .expect("pinned lossless_numeric_cast requires update bounds to fit u16");
        recordGLCommand(GLCommand::FrontFace(if targetBottomUp { GL_CW } else { GL_CCW }));
        let drawList = desc
            .drawList
            .expect("flush descriptor carries a draw list")
            .as_ref();

        // SAFETY: the flush owns the live, immutable batch chain throughout submission.
        for batch in unsafe { drawList.iter() } {
            let drawType = batch.drawType;
            let shaderFeatures = if desc.interlockMode == gpu::InterlockMode::atomics {
                desc.combinedShaderFeatures
            } else {
                batch.shaderFeatures
            };
            let mut shaderMiscFlags = batch.shaderMiscFlags;
            if desc.interlockMode != gpu::InterlockMode::depthStencil {
                shaderMiscFlags |= context
                    .m_plsImpl
                    .as_deref()
                    .expect("non-MSAA GL flush requires final PLS implementation")
                    .shaderMiscFlags(desc, drawType);
            }
            let props = StandardPipelineProps {
                drawType,
                shaderFeatures,
                interlockMode: desc.interlockMode,
                shaderMiscFlags,
                #[cfg(feature = "with-rive-tools")]
                synthesizedFailureType: desc.synthesizedFailureType,
            };
            let Some(drawProgram) = tryGetPipeline(context, &props) else {
                continue;
            };
            let drawProgram = &*drawProgram;
            context.m_state.borrow_mut().bindProgram(drawProgram.id());

            if let Some(imageTexture) = batch.imageTexture {
                let texture = textureGL(imageTexture, &execution);
                let textureExecution = (&*texture.rust_execution).clone();
                assert!(textureExecution.sameDomain(&execution));
                assert_eq!(textureExecution.generation(), execution.generation());
                recordGLCommand(GLCommand::ActiveTexture(GL_TEXTURE0 + IMAGE_TEXTURE_IDX));
                recordGLCommand(GLCommand::BindTexture(
                    GL_TEXTURE_2D,
                    texture.m_texture.id(),
                ));
                glutils::SetTexture2DSamplingParamsFromSampler(batch.imageSampler);
            }

            let mut pipelineState =
                crate::mechanical_port::source::renderer::src::gpu_cpp::get_pipeline_state_for_batch(
                    batch,
                    desc.interlockMode,
                    desc.fixedFunctionColorOutput,
                    context.platformFeatures(),
            );
            if desc.interlockMode != gpu::InterlockMode::depthStencil {
                context
                    .m_plsImpl
                    .as_deref()
                    .expect("non-MSAA GL flush requires final PLS implementation")
                    .applyPipelineStateOverrides(
                        batch,
                        desc,
                        context.platformFeatures(),
                        &mut pipelineState,
                    );
            } else {
                let needsClipPlanes = hasShaderFeature(
                    shaderFeatures,
                    gpu::ShaderFeatures::ENABLE_CLIP_RECT,
                );
                if needsClipPlanes != clipPlanesEnabled {
                    for plane in [
                        GL_CLIP_DISTANCE0_EXT,
                        GL_CLIP_DISTANCE1_EXT,
                        GL_CLIP_DISTANCE2_EXT,
                        GL_CLIP_DISTANCE3_EXT,
                    ] {
                        recordGLCommand(if needsClipPlanes {
                            GLCommand::Enable(plane)
                        } else {
                            GLCommand::Disable(plane)
                        });
                    }
                    clipPlanesEnabled = needsClipPlanes;
                }
            }

            if batch.barriers.0
                & (gpu::BarrierFlags::plsAtomic.0 | gpu::BarrierFlags::plsAtomicPreResolve.0)
                != 0
            {
                assert_eq!(desc.interlockMode, gpu::InterlockMode::atomics);
                context
                    .m_plsImpl
                    .as_deref_mut()
                    .expect("atomic barrier requires final PLS implementation")
                    .barrier(desc);
            } else if batch.barriers.0 & gpu::BarrierFlags::dstBlend.0 != 0 {
                assert!(!context.m_capabilities.KHR_blend_equation_advanced_coherent());
                if context.m_capabilities.KHR_blend_equation_advanced() {
                    recordGLCommand(GLCommand::BlendBarrierKHR);
                } else {
                    assert_eq!(desc.interlockMode, gpu::InterlockMode::depthStencil);
                    assert!(batch.dstReadList.is_some());
                    renderTargetGL(renderTargetHandle, &execution)
                        .baseMut()
                        .bindDstColorFramebuffer(GL_DRAW_FRAMEBUFFER);
                    context.m_state.borrow_mut().disableScissor();
                    if context.m_capabilities.avoidPartialFramebufferBlits {
                        glutils::BlitFramebuffer(
                            gpu::IAABB::MakeWH(targetWidth, targetHeight),
                            targetHeight,
                            targetBottomUp,
                            GL_COLOR_BUFFER_BIT,
                        );
                    } else {
                        let mut draw = batch
                            .dstReadList
                            .map_or(std::ptr::null(), |draw| draw.as_ptr());
                        while !draw.is_null() {
                            assert_ne!((*draw).blendMode(), nux_render_api::BlendMode::SrcOver);
                            glutils::BlitFramebuffer(
                                desc.renderTargetUpdateBounds
                                    .intersect(*(*draw).pixelBounds()),
                                targetHeight,
                                targetBottomUp,
                                GL_COLOR_BUFFER_BIT,
                            );
                            draw = (*draw).nextDstRead();
                        }
                    }
                    let _ = renderTargetGL(renderTargetHandle, &execution)
                        .bindFramebufferForDepthStencilMode(context, desc.msaaSampleCount as i32, None, None);
                }
            }

            if let Some(scissor) = batch.scissorRect {
                let scissor = fullUpdateScissorRect.intersectOrEmpty(scissor);
                let mut state = context.m_state.borrow_mut();
                state.setPipelineState(&pipelineState, ScissorAction::ignore);
                state.setScissorU16(scissor, targetHeight, targetBottomUp);
            } else {
                context
                    .m_state
                    .borrow_mut()
                    .setPipelineState(&pipelineState, ScissorAction::disable);
            }

            match drawType {
                gpu::DrawType::midpointFanPatches
                | gpu::DrawType::midpointFanCenterAAPatches
                | gpu::DrawType::outerCurvePatches => {
                    context.m_state.borrow_mut().bindVAO(context.m_drawVAO.id());
                    if desc.interlockMode == gpu::InterlockMode::rasterOrdering {
                        withDetachedPixelLocalStorage(
                            context,
                            "raster ordering requires final PLS implementation",
                            |pls, context| {
                                pls.ensureRasterOrderingEnabled(context, desc, true)
                            },
                        );
                    }
                    drawIndexedInstancedNoInstancedAttribs(
                        context,
                        GL_TRIANGLES,
                        batch.indexCountPerInstance,
                        batch.baseIndex,
                        batch.elementCount(),
                        batch.baseElement(),
                        drawProgram.baseInstanceUniformLocation(),
                        &mut flushInjector,
                    );
                }
                gpu::DrawType::stencilMidpointFanBorrowedCoverage
                | gpu::DrawType::stencilMidpointFans
                | gpu::DrawType::stencilMidpointFanReset
                | gpu::DrawType::stencilMidpointFanWinding
                | gpu::DrawType::stencilMidpointFanCover
                | gpu::DrawType::stencilOuterCubicBorrowedCoverage
                | gpu::DrawType::stencilOuterCubicReset
                | gpu::DrawType::stencilOuterCubicWinding
                | gpu::DrawType::stencilOuterCubicCover
                | gpu::DrawType::stencilOuterCubics
                | gpu::DrawType::depthStrokes
                | gpu::DrawType::depthAAStrokes
                | gpu::DrawType::depthAAOuterHairline => {
                    assert_eq!(desc.interlockMode, gpu::InterlockMode::depthStencil);
                    context.m_state.borrow_mut().bindVAO(context.m_drawVAO.id());
                    // SAFETY: range nodes belong to this flush and stay live and immutable while drawing.
                    for draw in unsafe { DSIndexRangeChunker::drawsForBatch(batch) } {
                        let indexOffset = batch.baseIndex as usize * std::mem::size_of::<u16>();
                        recordGLCommand(GLCommand::Uniform1iLocation {
                            location: drawProgram.baseVertexUniformLocation(),
                            value: draw.baseVertex,
                        });
                        recordGLCommand(GLCommand::DrawElements {
                            mode: GL_TRIANGLES,
                            count: draw.indexCount,
                            type_: GL_UNSIGNED_SHORT,
                            offset: indexOffset as u32,
                        });
                    }
                }
                gpu::DrawType::stencilDynamicMidpointFans
                | gpu::DrawType::stencilDynamicOuterCubics => {
                    // Both combined fills share a program and use the same
                    // borrowed-coverage, main-fill, then stencil-reset states.
                    context.m_state.borrow_mut().bindVAO(context.m_drawVAO.id());
                    let passStates = gpu::DSDynamicFillPipelineStates::new(
                        desc,
                        batch,
                        shaderMiscFlags,
                        context.platformFeatures(),
                    );
                    // SAFETY: all range links are frame-owned and immutable throughout this submission.
                    for range in unsafe { batch.elementRanges() } {
                        for passState in &passStates {
                            // Scissor was already decided before the switch.
                            context.m_state.borrow_mut().setPipelineState(
                                passState,
                                ScissorAction::ignore,
                            );
                            // SAFETY: range is borrowed from this live frame-owned batch chain.
                            for draw in unsafe { DSIndexRangeChunker::drawsForDynamicFillSubpass(
                                batch, range, passState,
                            ) } {
                                let indexOffset = batch.baseIndex as usize * std::mem::size_of::<u16>();
                                recordGLCommand(GLCommand::Uniform1iLocation {
                                    location: drawProgram.baseVertexUniformLocation(),
                                    value: draw.baseVertex,
                                });
                                recordGLCommand(GLCommand::DrawElements {
                                    mode: GL_TRIANGLES,
                                    count: draw.indexCount,
                                    type_: GL_UNSIGNED_SHORT,
                                    offset: indexOffset as u32,
                                });
                            }
                        }
                    }
                }
                gpu::DrawType::clipReset => {
                    context
                        .m_state
                        .borrow_mut()
                        .bindVAO(context.m_trianglesVAO.id());
                    recordGLCommand(GLCommand::DrawArrays {
                        mode: GL_TRIANGLES,
                        first: batch.baseElement(),
                        count: batch.elementCount(),
                    });
                }
                gpu::DrawType::interiorTriangulation | gpu::DrawType::featherAtlasBlit => {
                    context
                        .m_state
                        .borrow_mut()
                        .bindVAO(context.m_trianglesVAO.id());
                    if desc.interlockMode == gpu::InterlockMode::rasterOrdering {
                        withDetachedPixelLocalStorage(
                            context,
                            "raster ordering requires final PLS implementation",
                            |pls, context| pls.ensureRasterOrderingEnabled(
                                context,
                                desc,
                                drawType != gpu::DrawType::interiorTriangulation,
                            ),
                        );
                    }
                    recordGLCommand(GLCommand::DrawArrays {
                        mode: GL_TRIANGLES,
                        first: batch.baseElement(),
                        count: batch.elementCount(),
                    });
                    if desc.interlockMode == gpu::InterlockMode::rasterOrdering
                        && drawType != gpu::DrawType::featherAtlasBlit
                    {
                        context
                            .m_plsImpl
                            .as_deref_mut()
                            .expect("raster ordering requires final PLS implementation")
                            .barrier(desc);
                    }
                }
                gpu::DrawType::imageRect => {
                    assert_eq!(desc.interlockMode, gpu::InterlockMode::atomics);
                    assert!(context
                        .m_plsImpl
                        .as_deref()
                        .expect("atomic image draw requires final PLS implementation")
                        .rasterOrderingKnownDisabled());
                    assert_ne!(context.m_imageRectVAO.id(), 0);
                    let mut state = context.m_state.borrow_mut();
                    state.bindVAO(context.m_imageRectVAO.id());
                    state.bindBuffer(
                        GL_ARRAY_BUFFER,
                        glBufferId(context.base.imageRectInstanceBufferRing()),
                    );
                    drop(state);
                    setInstanceAttribs(
                        batch.baseElement() as usize
                            * std::mem::size_of::<gpu::ImageRectInstance>(),
                        std::mem::size_of::<gpu::ImageRectInstance>() as GLsizei,
                        gpu::ImageRectInstance::getAttributes(),
                    );
                    recordGLCommand(GLCommand::DrawElementsInstanced {
                        mode: GL_TRIANGLES,
                        count: batch.indexCountPerInstance,
                        type_: GL_UNSIGNED_SHORT,
                        offset: batch
                            .baseIndex
                            .checked_mul(std::mem::size_of::<u16>() as u32)
                            .expect("image rect index offset fits u32"),
                        instanceCount: batch.elementCount(),
                    });
                }
                gpu::DrawType::imageMesh => {
                    let (Some(vertex), Some(uv), Some(index)) =
                        (batch.vertexBuffer, batch.uvBuffer, batch.indexBuffer)
                    else {
                        continue;
                    };
                    if !vertex.as_ref().canRTTICastTo(RenderBufferGLImpl::LITE_RTTI_TYPE_ID)
                        || !uv.as_ref().canRTTICastTo(RenderBufferGLImpl::LITE_RTTI_TYPE_ID)
                        || !index.as_ref().canRTTICastTo(RenderBufferGLImpl::LITE_RTTI_TYPE_ID)
                    {
                        continue;
                    }
                    let vertex = &*vertex.as_ptr().cast::<RenderBufferGLImpl>();
                    let uv = &*uv.as_ptr().cast::<RenderBufferGLImpl>();
                    let index = &*index.as_ptr().cast::<RenderBufferGLImpl>();
                    for buffer in [vertex, uv, index] {
                        let state = buffer.state().borrow();
                        let domain = state
                            .executionDomain()
                            .expect("GL render buffer retains execution domain");
                        assert_eq!(domain.key(), execution.domain().key());
                        assert_eq!(state.m_executionGeneration, execution.generation());
                    }
                    let mut state = context.m_state.borrow_mut();
                    state.bindVAO(context.m_imageMeshVAO.id());
                    state.bindBuffer(GL_ARRAY_BUFFER, vertex.bufferID());
                    drop(state);
                    recordGLCommand(GLCommand::VertexAttribPointer {
                        index: 0,
                        size: 2,
                        type_: GL_FLOAT,
                        normalized: GL_FALSE,
                        stride: 0,
                        offset: 0,
                    });
                    let mut state = context.m_state.borrow_mut();
                    state.bindBuffer(GL_ARRAY_BUFFER, uv.bufferID());
                    drop(state);
                    recordGLCommand(GLCommand::VertexAttribPointer {
                        index: 1,
                        size: 2,
                        type_: GL_FLOAT,
                        normalized: GL_FALSE,
                        stride: 0,
                        offset: 0,
                    });
                    let mut state = context.m_state.borrow_mut();
                    state.bindBuffer(
                        GL_ARRAY_BUFFER,
                        glBufferId(context.base.imageMeshInstanceBufferRing()),
                    );
                    drop(state);
                    setInstanceAttribs(
                        batch.baseElement() as usize
                            * std::mem::size_of::<gpu::ImageMeshInstance>(),
                        std::mem::size_of::<gpu::ImageMeshInstance>() as GLsizei,
                        gpu::ImageMeshInstance::getAttributes(),
                    );
                    context
                        .m_state
                        .borrow_mut()
                        .bindBuffer(GL_ELEMENT_ARRAY_BUFFER, index.bufferID());
                    if desc.interlockMode == gpu::InterlockMode::rasterOrdering {
                        withDetachedPixelLocalStorage(
                            context,
                            "raster ordering requires final PLS implementation",
                            |pls, context| {
                                pls.ensureRasterOrderingEnabled(context, desc, true)
                            },
                        );
                    }
                    recordGLCommand(GLCommand::DrawElementsInstanced {
                        mode: GL_TRIANGLES,
                        count: batch.indexCountPerInstance,
                        type_: GL_UNSIGNED_SHORT,
                        offset: batch
                            .baseIndex
                            .checked_mul(std::mem::size_of::<u16>() as u32)
                            .expect("image mesh index offset fits u32"),
                        instanceCount: batch.elementCount(),
                    });
                }
                gpu::DrawType::renderPassResolve => {
                    assert_eq!(desc.interlockMode, gpu::InterlockMode::atomics);
                    assert!(context
                        .m_plsImpl
                        .as_deref()
                        .expect("atomic resolve requires final PLS implementation")
                        .rasterOrderingKnownDisabled());
                    if context.m_capabilities.ANGLE_polygon_mode() && desc.wireframe {
                        recordGLCommand(GLCommand::PolygonModeANGLE {
                            face: GL_FRONT_AND_BACK,
                            mode: GL_FILL_ANGLE,
                        });
                    }
                    context.m_state.borrow_mut().bindVAO(context.m_emptyVAO.id());
                    recordGLCommand(GLCommand::DrawArrays {
                        mode: GL_TRIANGLE_STRIP,
                        first: 0,
                        count: 4,
                    });
                }
                gpu::DrawType::renderPassInitialize => {
                    panic!("renderPassInitialize is never executed as a GL draw batch")
                }
            }
        }

        if desc.interlockMode != gpu::InterlockMode::depthStencil {
            withDetachedPixelLocalStorage(
                context,
                "non-MSAA GL flush requires final PLS implementation",
                |pls, context| pls.deactivatePixelLocalStorage(context, desc),
            );
        } else {
            recordGLCommand(GLCommand::InvalidateFramebuffer {
                target: GL_FRAMEBUFFER,
                attachments: msaaDepthStencilColor[..2].to_vec(),
            });
            if msaaResolveAction == MSAAResolveAction::framebufferBlit {
                renderTargetGL(renderTargetHandle, &execution)
                    .bindDestinationFramebuffer(GL_DRAW_FRAMEBUFFER);
                context
                    .m_state
                    .borrow_mut()
                    .setPipelineState(&gpu::COLOR_ONLY_PIPELINE_STATE, ScissorAction::disable);
                glutils::BlitFramebuffer(
                    desc.renderTargetUpdateBounds,
                    targetHeight,
                    targetBottomUp,
                    GL_COLOR_BUFFER_BIT,
                );
                recordGLCommand(GLCommand::InvalidateFramebuffer {
                    target: GL_READ_FRAMEBUFFER,
                    attachments: vec![msaaDepthStencilColor[2]],
                });
            }
            if hasShaderFeature(
                desc.combinedShaderFeatures,
                gpu::ShaderFeatures::ENABLE_ADVANCED_BLEND,
            ) && context.m_capabilities.KHR_blend_equation_advanced_coherent()
            {
                recordGLCommand(GLCommand::Disable(GL_BLEND_ADVANCED_COHERENT_KHR));
            }
            if clipPlanesEnabled {
                for plane in [
                    GL_CLIP_DISTANCE0_EXT,
                    GL_CLIP_DISTANCE1_EXT,
                    GL_CLIP_DISTANCE2_EXT,
                    GL_CLIP_DISTANCE3_EXT,
                ] {
                    recordGLCommand(GLCommand::Disable(plane));
                }
            }
        }

        if fencePolyfilledBufferTextures {
            context.m_polyfillBufferTextureFences[context.m_polyfillBufferTextureIdx].insert();
            context.m_polyfillBufferTextureIdx = (context.m_polyfillBufferTextureIdx + 1) % gpu::kBufferRingSize as usize;
        }
        recordGLCommand(GLCommand::Flush);
        recordGLCommand(GLCommand::FrontFace(GL_CW));
    });
}

fn glString(bytes: &[u8]) -> &str {
    let bytes = bytes.split(|byte| *byte == 0).next().unwrap_or(bytes);
    std::str::from_utf8(bytes).unwrap_or("")
}

// The upstream scanf subset: unsigned decimal fields, literal matching, and
// C-locale whitespace. Writes completed fields even if a later literal fails.
fn scanVersion(text: &str, format: &str, values: &mut [u32]) -> usize {
    let text = text.as_bytes();
    let format = format.as_bytes();
    let mut input = 0;
    let mut pattern = 0;
    let mut count = 0;
    let is_space = |byte: u8| matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
    while let Some(&token) = format.get(pattern).filter(|&&token| token != 0) {
        if token == b'%' {
            pattern += 1; // The only conversion in the fixed formats is %u.
            while text.get(input).is_some_and(|&byte| is_space(byte)) {
                input += 1;
            }
            if !text.get(input).is_some_and(u8::is_ascii_digit) || count == values.len() {
                break;
            }
            let mut number = 0u32;
            while let Some(&digit) = text.get(input).filter(|digit| digit.is_ascii_digit()) {
                number = number
                    .wrapping_mul(10)
                    .wrapping_add(u32::from(digit - b'0'));
                input += 1;
            }
            values[count] = number;
            count += 1;
        } else if is_space(token) {
            while text.get(input).is_some_and(|&byte| is_space(byte)) {
                input += 1;
            }
        } else {
            let actual = text.get(input).copied().unwrap_or(0);
            input += 1;
            if actual != token {
                break;
            }
        }
        pattern += 1;
    }
    count
}

fn makeContextOwnerInCurrent(
    options: ContextOptions,
    executionDomain: GLExecutionDomain,
    finalPLSFactory: Option<&dyn PixelLocalStorageFactory>,
) -> Option<Box<RenderContextGLImpl>> {
    let glVersionBytes = executionDomain
        .getString(GL_VERSION)
        .expect("source dereferences non-null glGetString(GL_VERSION)");
    let rendererToken = if executionDomain.enableWebGLExtension("WEBGL_debug_renderer_info") {
        GL_UNMASKED_RENDERER_WEBGL
    } else {
        GL_RENDERER
    };
    let rendererBytes = executionDomain
        .getString(rendererToken)
        .expect("source dereferences non-null GL renderer string");
    let glVersion = glString(&glVersionBytes);
    let renderer = glString(&rendererBytes);

    let mut capabilities = GLCapabilities::default();
    capabilities.setIsGLES(true);
    capabilities.setIsANGLESystemDriver(renderer.contains("ANGLE"));
    capabilities.setIsAdreno(renderer.contains("Adreno"));
    capabilities.setIsMali(renderer.contains("Mali"));
    capabilities.setIsPowerVR(renderer.contains("PowerVR"));
    capabilities.setIsIntel(renderer.contains("Intel"));
    let mut versions = [0; 4];
    if capabilities.isPowerVR() {
        scanVersion(glVersion, "OpenGL ES %u.%u build %u.%u@", &mut versions);
    } else {
        scanVersion(glVersion, "OpenGL ES %u.%u", &mut versions[..2]);
    }
    capabilities.contextVersionMajor = versions[0];
    capabilities.contextVersionMinor = versions[1];
    capabilities.vendorDriverVersionMajor = versions[2];
    capabilities.vendorDriverVersionMinor = versions[3];
    if capabilities.isAdreno() {
        let mut series = [0];
        scanVersion(renderer, "Adreno (TM) %u", &mut series);
        capabilities.adrenoSeries = series[0];
    }
    if !capabilities.isContextVersionAtLeast(3, 0) {
        eprintln!(
            "OpenGL ES {}.{} not supported. Minimum supported version is 3.0.",
            capabilities.contextVersionMajor, capabilities.contextVersionMinor
        );
        return None;
    }

    capabilities.maxSupportedInstancesPerFlush = if capabilities.isMali()
        || capabilities.isPowerVR()
        || capabilities.isAdreno() && capabilities.adrenoSeries < 600
    {
        (1 << 13) - 1
    } else {
        u32::MAX
    };
    capabilities.setSupportsETC2(true);
    if capabilities.isContextVersionAtLeast(3, 1) {
        capabilities.setARB_shader_storage_buffer_object(true);
    }
    if capabilities.isContextVersionAtLeast(3, 2) {
        capabilities.setOES_shader_image_atomic(true);
    }

    if super::pls_impl_webgl_impl::webglEnableShaderPixelLocalStorageCoherent(&executionDomain) {
        capabilities.setANGLE_shader_pixel_local_storage(true);
        capabilities.setANGLE_shader_pixel_local_storage_coherent(true);
    }
    if super::pls_impl_webgl_impl::webglEnableProvokingVertex(&executionDomain) {
        capabilities.setANGLE_provoking_vertex(true);
    }
    capabilities.setEXT_clip_cull_distance(
        executionDomain.enableWebGLExtension("WEBGL_clip_cull_distance"),
    );
    capabilities.setEXT_color_buffer_half_float(
        executionDomain.enableWebGLExtension("EXT_color_buffer_half_float"),
    );
    capabilities.setOES_texture_half_float_linear(
        executionDomain.enableWebGLExtension("OES_texture_half_float_linear"),
    );
    capabilities
        .setEXT_color_buffer_float(executionDomain.enableWebGLExtension("EXT_color_buffer_float"));
    capabilities.setEXT_float_blend(executionDomain.enableWebGLExtension("EXT_float_blend"));
    capabilities.setKHR_parallel_shader_compile(
        executionDomain.enableWebGLExtension("KHR_parallel_shader_compile"),
    );
    capabilities.setEXT_texture_compression_s3tc(
        executionDomain.enableWebGLExtension("WEBGL_compressed_texture_s3tc"),
    );
    capabilities.setEXT_texture_compression_bptc(
        executionDomain.enableWebGLExtension("EXT_texture_compression_bptc"),
    );
    capabilities.setKHR_texture_compression_astc_ldr(
        executionDomain.enableWebGLExtension("WEBGL_compressed_texture_astc"),
    );

    let storageBuffersAreCore = if capabilities.isGLES() {
        capabilities.isContextVersionAtLeast(3, 1)
    } else {
        capabilities.isContextVersionAtLeast(4, 3)
    };
    if capabilities.ARB_shader_storage_buffer_object()
        && capabilities.isIntel()
        && !storageBuffersAreCore
    {
        capabilities.setARB_shader_storage_buffer_object(false);
    }
    if capabilities.ARB_shader_storage_buffer_object()
        && executionDomain.getInteger(GL_MAX_VERTEX_SHADER_STORAGE_BLOCKS)
            < gpu::kMaxStorageBuffers as GLint
    {
        capabilities.setARB_shader_storage_buffer_object(false);
    }
    if capabilities.OES_shader_image_atomic()
        && (capabilities.isMali()
            || capabilities.isPowerVR()
            || capabilities.isAdreno() && !renderer.contains("Adreno (TM) 640"))
    {
        capabilities.setOES_shader_image_atomic(false);
    }
    if capabilities.ANGLE_base_vertex_base_instance_shader_builtin()
        && capabilities.isANGLESystemDriver()
    {
        capabilities.setANGLE_base_vertex_base_instance_shader_builtin(false);
    }
    if capabilities.EXT_clip_cull_distance() && capabilities.isANGLESystemDriver() {
        capabilities.setEXT_clip_cull_distance(false);
    }
    if capabilities.EXT_multisampled_render_to_texture() {
        if renderer.contains("Direct3D")
            || capabilities.isPowerVR() && !capabilities.isVendorDriverVersionAtLeast(1, 13)
        {
            capabilities.setEXT_multisampled_render_to_texture(false);
        }
    }
    if options.disableFragmentShaderInterlock {
        capabilities.setARB_fragment_shader_interlock(false);
        capabilities.setINTEL_fragment_shader_ordering(false);
    }
    if capabilities.EXT_shader_pixel_local_storage2()
        && capabilities.isPowerVR()
        && !capabilities.isVendorDriverVersionAtLeast(1, 11)
    {
        capabilities.usePixelLocalStorage2AsWorkaround = true;
    }
    if capabilities.ANGLE_shader_pixel_local_storage() && renderer.contains("Direct3D11") {
        capabilities.avoidTexture2DArrayWithWebGLPLS = true;
    }
    capabilities.avoidTexSubImage2DOnInFlightTextures = capabilities.isMali();

    let plsImpl = if !options.disablePixelLocalStorage
        && capabilities.ANGLE_shader_pixel_local_storage_coherent()
        && !capabilities.isAdreno()
    {
        let Some(factory) = finalPLSFactory else {
            eprintln!(
                "WEBGL_shader_pixel_local_storage_coherent requires component097 PLSImplWebGL"
            );
            return None;
        };
        Some(factory.MakePLSImplWebGL())
    } else {
        None
    };

    Some(newContextOwner(
        rendererBytes,
        capabilities,
        plsImpl,
        options.shaderCompilationMode,
        executionDomain,
    ))
}

fn makeContextInCurrent(
    options: ContextOptions,
    executionDomain: GLExecutionDomain,
    finalPLSFactory: Option<&dyn PixelLocalStorageFactory>,
) -> Option<std::pin::Pin<Box<RenderContext>>> {
    let implementation = makeContextOwnerInCurrent(options, executionDomain, finalPLSFactory)?;
    Some(<RenderContext as RenderContextContract>::new(
        implementation,
    ))
}

pub(crate) fn MakeContext(
    options: ContextOptions,
    provider: Box<dyn GLExecutionProvider>,
) -> Option<std::pin::Pin<Box<RenderContext>>> {
    let executionDomain = GLExecutionDomain::new(provider);
    let result = executionDomain.withCurrent(|| {
        makeContextInCurrent(
            options,
            executionDomain.clone(),
            Some(&super::pls_impl_webgl_impl::PLS_IMPL_WEBGL_FACTORY),
        )
    });
    if result.is_none() {
        executionDomain.shutdown();
    }
    result
}

impl RenderContextHelperImplAccess for RenderContextGLImpl {
    fn renderContextHelperImpl(&self) -> &RenderContextHelperImpl {
        &self.base
    }

    fn renderContextHelperImplMut(&mut self) -> &mut RenderContextHelperImpl {
        &mut self.base
    }
}

impl RenderContextHelperBufferFactoryContract for RenderContextGLImpl {
    fn makeUniformBufferRing(
        &mut self,
        capacityInBytes: usize,
    ) -> Option<Box<dyn BufferRingContract>> {
        makeUniformBufferRing(self, capacityInBytes)
    }

    fn makeStorageBufferRing(
        &mut self,
        capacityInBytes: usize,
        bufferStructure: gpu::StorageBufferStructure,
    ) -> Option<Box<dyn BufferRingContract>> {
        makeStorageBufferRing(self, capacityInBytes, bufferStructure)
    }

    fn makeVertexBufferRing(
        &mut self,
        capacityInBytes: usize,
    ) -> Option<Box<dyn BufferRingContract>> {
        makeVertexBufferRing(self, capacityInBytes)
    }
}

impl RenderContextHelperBackendContract for RenderContextGLImpl {
    #[cfg(feature = "with-rive-tools")]
    fn testingOnly_setShaderCompilationMode(
        &mut self,
        mode: ShaderCompilationMode,
    ) -> ShaderCompilationMode {
        self.m_pipelineManager
            .base
            .testingOnly_setShaderCompilationMode(mode)
    }

    fn makeRenderBuffer(
        &mut self,
        ty: RenderBufferType,
        flags: RenderBufferFlags,
        bytes: usize,
    ) -> rcp<RenderBuffer> {
        makeRenderBuffer(self, ty, flags, bytes)
    }

    fn makeImageTexture(
        &mut self,
        width: u32,
        height: u32,
        levels: u32,
        format: GPUTextureFormat,
        data: &[u8],
        blockWidth: u8,
        blockHeight: u8,
        srgb: bool,
        generateRemainingMips: bool,
    ) -> rcp<RiveTexture> {
        makeImageTexture(
            self,
            width,
            height,
            levels,
            format,
            data,
            blockWidth,
            blockHeight,
            srgb,
            generateRemainingMips,
        )
    }

    unsafe fn ensureCanvasBacking(&mut self, canvas: *mut RenderCanvas) {
        unsafe { ensureCanvasBacking(self, canvas) }
    }

    #[cfg(any(
        feature = "native-ore-metal-experimental",
        feature = "native-ore-vulkan-experimental",
        feature = "ore-gl"
    ))]
    fn makeOreContext(
        &mut self,
    ) -> Option<Box<crate::mechanical_port::source::include::rive::factory_hpp::OreContext>> {
        makeOreContext(self)
    }

    unsafe fn preBeginFrame(&mut self, context: *mut RenderContext) {
        unsafe { preBeginFrame(self, context) }
    }

    fn resizeGradientTexture(&mut self, width: u32, height: u32) {
        resizeGradientTexture(self, width, height)
    }

    fn resizeTessellationTexture(&mut self, width: u32, height: u32) {
        resizeTessellationTexture(self, width, height)
    }

    fn resizeFeatherAtlasTexture(&mut self, width: u32, height: u32) {
        resizeFeatherAtlasTexture(self, width, height)
    }

    fn resizeTransientPLSBacking(&mut self, width: u32, height: u32, planes: u32) {
        resizeTransientPLSBacking(self, width, height, planes)
    }

    fn resizeAtomicCoverageBacking(&mut self, width: u32, height: u32) {
        resizeAtomicCoverageBacking(self, width, height)
    }

    unsafe fn flush(&mut self, descriptor: &gpu::FlushDescriptor) {
        unsafe { flush(self, descriptor) }
    }

    fn scrubStateAfterOre(&mut self) {
        scrubStateAfterOre(self)
    }
}

unsafe fn dropProgram(program: &mut ManuallyDrop<Program>, _currentGeneration: bool) {
    unsafe { ManuallyDrop::drop(program) };
}

unsafe fn dropShader(shader: &mut ManuallyDrop<Shader>, _currentGeneration: bool) {
    unsafe { ManuallyDrop::drop(shader) };
}

unsafe fn dropTexture(texture: &mut ManuallyDrop<GLTexture>, _currentGeneration: bool) {
    unsafe { ManuallyDrop::drop(texture) };
}

unsafe fn dropFramebuffer(framebuffer: &mut ManuallyDrop<Framebuffer>, _currentGeneration: bool) {
    unsafe { ManuallyDrop::drop(framebuffer) };
}

unsafe fn dropBuffer(buffer: &mut ManuallyDrop<Buffer>, _currentGeneration: bool) {
    unsafe { ManuallyDrop::drop(buffer) };
}

unsafe fn dropVAO(vao: &mut ManuallyDrop<VAO>, _currentGeneration: bool) {
    unsafe { ManuallyDrop::drop(vao) };
}

fn preparePipelineManagerForDrop(manager: &mut GLPipelineManager, currentGeneration: bool) {
    let state = &mut *manager.base;
    state.m_isDone = true;
    state.m_newJobCV.notify_all();
    state.m_jobCompleteCV.notify_all();
    state.m_sharedObjectReadyCV.notify_all();
    assert!(
        state.m_jobThread.is_none(),
        "the GL subclass never starts the AsyncPipelineManager CPU worker"
    );
    state.m_jobQueue.clear();
    state.m_activePipelineCreationCount = 0;
    state.m_currentThreadPipelineKey = None;
    if !currentGeneration {
        for pipeline in state
            .m_pipelines
            .values_mut()
            .filter_map(Option::as_deref_mut)
        {
            pipeline.m_id = 0;
        }
        for completed in &mut state.m_completedJobs {
            completed.program.m_id = 0;
        }
        for shader in state
            .m_fragmentShaderMap
            .values_mut()
            .chain(state.m_vertexShaderMap.values_mut())
            .filter_map(Option::as_deref_mut)
        {
            shader.m_id = 0;
        }
    }
    // Programs own raw shader pointers, so release all programs before their
    // cached shader owners, matching the source AsyncPipelineManager teardown.
    state.m_completedJobs.clear();
    state.m_pipelines.clear();
    state.m_fragmentShaderMap.clear();
    state.m_vertexShaderMap.clear();
}

unsafe fn destroyContextSourceFields(context: &mut RenderContextGLImpl, currentGeneration: bool) {
    if currentGeneration {
        recordGLCommand(GLCommand::DeleteTexture(context.m_gradientTexture));
        recordGLCommand(GLCommand::DeleteTexture(context.m_tessVertexTexture));
        context.m_state.borrow_mut().invalidate();
    }
    context.m_gradientTexture = 0;
    context.m_tessVertexTexture = 0;

    // Exact reverse declaration order for every nontrivial source field.
    unsafe { ManuallyDrop::drop(&mut context.m_state) };
    for fence in context.m_polyfillBufferTextureFences.iter_mut().rev() {
        unsafe { std::ptr::drop_in_place(fence) };
    }
    unsafe { dropProgram(&mut context.m_blitAsDrawProgram, currentGeneration) };
    unsafe { dropVAO(&mut context.m_emptyVAO, currentGeneration) };
    unsafe { dropVAO(&mut context.m_imageMeshVAO, currentGeneration) };
    unsafe { dropBuffer(&mut context.m_imageRectIndexBuffer, currentGeneration) };
    unsafe { dropBuffer(&mut context.m_imageRectVertexBuffer, currentGeneration) };
    unsafe { dropVAO(&mut context.m_imageRectVAO, currentGeneration) };
    unsafe { dropVAO(&mut context.m_trianglesVAO, currentGeneration) };
    unsafe { dropBuffer(&mut context.m_patchIndicesBuffer, currentGeneration) };
    unsafe { dropBuffer(&mut context.m_patchVerticesBuffer, currentGeneration) };
    unsafe { dropVAO(&mut context.m_drawVAO, currentGeneration) };

    preparePipelineManagerForDrop(&mut context.m_pipelineManager, currentGeneration);
    unsafe { ManuallyDrop::drop(&mut context.m_pipelineManager.base) };
    unsafe { ManuallyDrop::drop(&mut context.m_pipelineManager) };

    unsafe { dropFramebuffer(&mut context.m_featherAtlasResolveFBO, currentGeneration) };
    unsafe { dropFramebuffer(&mut context.m_featherAtlasRenderFBO, currentGeneration) };
    unsafe { dropTexture(&mut context.m_featherAtlasTexture, currentGeneration) };
    unsafe { dropTexture(&mut context.m_featherAtlasRenderTexture, currentGeneration) };
    unsafe { dropVAO(&mut context.m_featherAtlasResolveVAO, currentGeneration) };
    unsafe { dropProgram(&mut context.m_featherAtlasResolveProgram, currentGeneration) };
    unsafe { dropProgram(&mut context.m_featherAtlasClearProgram, currentGeneration) };
    unsafe {
        dropShader(
            &mut context.m_featherAtlasResolveVertexShader,
            currentGeneration,
        )
    };
    unsafe { ManuallyDrop::drop(&mut context.m_featherAtlasStrokeProgram.m_program) };
    unsafe { ManuallyDrop::drop(&mut context.m_featherAtlasFillProgram.m_program) };
    unsafe { dropShader(&mut context.m_featherAtlasVertexShader, currentGeneration) };

    unsafe { dropFramebuffer(&mut context.m_tessellateFBO, currentGeneration) };
    unsafe { dropBuffer(&mut context.m_tessSpanIndexBuffer, currentGeneration) };
    unsafe { dropVAO(&mut context.m_tessellateVAO, currentGeneration) };
    unsafe { dropProgram(&mut context.m_tessellateProgram, currentGeneration) };
    unsafe { dropTexture(&mut context.m_gaussianIntegralTexture, currentGeneration) };
    unsafe { dropFramebuffer(&mut context.m_colorRampFBO, currentGeneration) };
    unsafe { dropVAO(&mut context.m_colorRampVAO, currentGeneration) };
    unsafe { dropProgram(&mut context.m_colorRampProgram, currentGeneration) };
    unsafe { ManuallyDrop::drop(&mut context.m_plsImpl) };
    unsafe { ManuallyDrop::drop(&mut context.base) };
}

impl Drop for RenderContextGLImpl {
    fn drop(&mut self) {
        let execution = (&*self.rust_execution).clone();
        let executionDomain = execution.domain().clone();
        if execution
            .withDeleteCurrent(|| unsafe { destroyContextSourceFields(self, true) })
            .is_none()
        {
            unsafe { destroyContextSourceFields(self, false) };
        }

        // Rust sidecars are after the complete source prefix. Retire the
        // renderer root only after every internal source owner is gone, but
        // keep the final-release domain alive for source-external Canvas,
        // image, and target owners. Their asynchronous late release closes the
        // domain after the last strong execution stamp disappears.
        executionDomain.retireRenderer();
        drop(execution);
        unsafe {
            ManuallyDrop::drop(&mut self.rust_source_renderer_string);
            ManuallyDrop::drop(&mut self.rust_execution);
        }
        drop(executionDomain);
    }
}

#[cfg(test)]
mod tests {
    include!("dynamic_msaa_flush_tests.rs");
    include!("async_ubershader_precreation_tests.rs");
    include!("texel_buffer_ring_gl_tests.rs");
    use super::*;

    #[cfg(feature = "with-rive-tools")]
    #[test]
    fn shader_compilation_mode_dispatch_selects_existing_uber_then_restores_specialized() {
        use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_impl_hpp::RenderContextImplContract;
        let commands = Rc::new(RefCell::new(Vec::new()));
        let domain = GLExecutionDomain::new(Box::new(CanvasTestProvider {
            commands: commands.clone(),
            lifecycleIngress: None,
            finalReleaseIngress: Rc::new(RefCell::new(None)),
            finalReleaseWake: std::sync::Arc::new(TestFinalReleaseWake::default()),
        }));
        let mut context = domain.withCurrent(|| {
            newComponent097TestContextOwner(GLCapabilities::default(), domain.clone())
        });
        let props = StandardPipelineProps {
            drawType: gpu::DrawType::midpointFanPatches,
            shaderFeatures: gpu::ShaderFeatures::NONE,
            interlockMode: gpu::InterlockMode::rasterOrdering,
            shaderMiscFlags: gpu::ShaderMiscFlags::none,
            synthesizedFailureType: gpu::SynthesizedFailureType::none,
        };
        let mut uber = props;
        uber.shaderFeatures = gpu::UbershaderFeaturesMaskFor(
            props.shaderFeatures,
            props.drawType,
            props.interlockMode,
            props.shaderMiscFlags,
            context.platformFeatures(),
        );
        assert_ne!(
            props.createKey(context.platformFeatures()),
            uber.createKey(context.platformFeatures())
        );
        // Ready cache entries exercise actual selection, not driver compilation.
        for (properties, id) in [(props, 77), (uber, 78)] {
            let key = properties.createKey(context.platformFeatures());
            let program = Box::new(DrawProgram {
                m_fragmentShader: std::ptr::null(),
                m_vertexShader: std::ptr::null(),
                m_pipelineStatus: PipelineStatus::ready,
                m_id: id,
                m_baseVertexUniformLocation: 24,
                m_baseInstanceUniformLocation: 23,
                m_state: ManuallyDrop::new((&*context.m_state).clone()),
                m_synthesizedFailureType: gpu::SynthesizedFailureType::none,
            });
            context
                .m_pipelineManager
                .base
                .m_pipelines
                .insert(key, Some(program));
        }
        let specialized = tryGetPipeline(&mut context, &props).unwrap();
        assert_eq!(unsafe { (*specialized).id() }, 77);
        let old = RenderContextImplContract::testingOnly_setShaderCompilationMode(
            &mut *context,
            ShaderCompilationMode::onlyUbershaders,
        );
        assert_eq!(old, ShaderCompilationMode::standard);
        assert_eq!(
            unsafe { (*tryGetPipeline(&mut context, &props).unwrap()).id() },
            78
        );
        assert_eq!(
            RenderContextImplContract::testingOnly_setShaderCompilationMode(&mut *context, old),
            ShaderCompilationMode::onlyUbershaders,
        );
        assert_eq!(tryGetPipeline(&mut context, &props), Some(specialized));
        assert_eq!(context.m_pipelineManager.base.m_pipelines.len(), 2);
        drop(context);
        domain.shutdown();
    }

    struct CanvasTestProvider {
        commands: Rc<RefCell<Vec<GLCommand>>>,
        lifecycleIngress: Option<GLContextLifecycleIngress>,
        finalReleaseIngress: Rc<RefCell<Option<GLFinalReleaseIngress>>>,
        finalReleaseWake: std::sync::Arc<TestFinalReleaseWake>,
    }

    impl GLExecutionProvider for CanvasTestProvider {
        fn installContextLifecycleIngress(&mut self, ingress: GLContextLifecycleIngress) {
            assert!(self.lifecycleIngress.replace(ingress).is_none());
        }

        fn installFinalReleaseIngress(
            &mut self,
            ingress: GLFinalReleaseIngress,
        ) -> std::sync::Arc<dyn nux_ore_metal::gpu_resource::ResourceFinalReleaseWake> {
            assert!(
                self.finalReleaseIngress
                    .borrow_mut()
                    .replace(ingress)
                    .is_none()
            );
            self.finalReleaseWake.clone()
        }

        fn submit(&mut self, command: GLCommand) {
            self.commands.borrow_mut().push(command);
        }

        fn generateObject(&mut self, _kind: GLObjectKind) -> GLuint {
            1
        }

        fn createProgram(&mut self) -> GLuint {
            1
        }

        fn createShader(&mut self, _shaderType: GLenum) -> GLuint {
            1
        }

        fn getInteger(&mut self, _parameter: GLenum) -> GLint {
            0
        }

        fn getFloat(&mut self, _parameter: GLenum) -> GLfloat {
            0.0
        }

        fn getString(&mut self, _parameter: GLenum) -> Option<Vec<u8>> {
            None
        }

        fn getExtension(&mut self, _index: GLuint) -> Option<Vec<u8>> {
            None
        }

        fn enableWebGLExtension(&mut self, _name: &str) -> bool {
            false
        }

        fn isObject(&mut self, _kind: GLObjectKind, _name: GLuint) -> bool {
            false
        }

        fn checkFramebufferStatus(&mut self, _target: GLenum) -> GLenum {
            GL_FRAMEBUFFER_COMPLETE
        }

        fn shaderParameter(&mut self, _shader: GLuint, _parameter: GLenum) -> GLint {
            0
        }

        fn shaderInfoLog(&mut self, _shader: GLuint, _maxLength: usize) -> Vec<u8> {
            Vec::new()
        }

        fn programParameter(&mut self, _program: GLuint, _parameter: GLenum) -> GLint {
            0
        }

        fn programInfoLog(&mut self, _program: GLuint, _maxLength: usize) -> Vec<u8> {
            Vec::new()
        }

        fn uniformBlockIndex(&mut self, _program: GLuint, _name: &[u8]) -> GLuint {
            0
        }

        fn uniformLocation(&mut self, _program: GLuint, _name: &[u8]) -> GLint {
            0
        }

        fn readPixelsRGBA8(&mut self, _x: i32, _y: i32, width: u32, height: u32) -> Vec<u8> {
            vec![0; width as usize * height as usize * 4]
        }

        fn contextLost(&mut self, _nextGeneration: u64) {}
    }

    #[test]
    fn frozen_implementation_receipt_is_locked() {
        assert_eq!(PINNED_SOURCE.lines().count(), 4155);
        assert_eq!(PINNED_SOURCE.len(), 134743);
    }

    #[test]
    fn version_scanner_preserves_literals_partial_fields_and_unsigned_wrap() {
        for (text, format, count, expected) in [
            ("4.6 vendor", "%u.%u", 2, [4, 6, 99, 99]),
            ("OpenGL ES 3.2", "OpenGL ES %u.%u", 2, [3, 2, 99, 99]),
            (
                "OpenGL\tES\n3.\u{b}2 build 1.13@abc",
                "OpenGL ES %u.%u build %u.%u@",
                4,
                [3, 2, 1, 13],
            ),
            ("OpenGLES3.2", "OpenGL ES %u.%u", 2, [3, 2, 99, 99]),
            (
                "OpenGL ES 3x2 build 1.13@",
                "OpenGL ES %u.%u build %u.%u@",
                1,
                [3, 99, 99, 99],
            ),
            (
                "OpenGL ES 3.2 vendor build 1.13@",
                "OpenGL ES %u.%u build %u.%u@",
                2,
                [3, 2, 99, 99],
            ),
            ("OpenGL ES +3.2", "OpenGL ES %u.%u", 0, [99; 4]),
            ("OpenGL ES -3.2", "OpenGL ES %u.%u", 0, [99; 4]),
            (
                "OpenGL ES 4294967297.2",
                "OpenGL ES %u.%u",
                2,
                [1, 2, 99, 99],
            ),
            (
                "OpenGL ES 3.2\0 build 1.13@",
                "OpenGL ES %u.%u build %u.%u@",
                2,
                [3, 2, 99, 99],
            ),
            (
                "Adreno (TM) 740 suffix",
                "Adreno (TM) %u",
                1,
                [740, 99, 99, 99],
            ),
            ("Adreno (TM) +740", "Adreno (TM) %u", 0, [99; 4]),
        ] {
            let mut values = [99; 4];
            assert_eq!(scanVersion(text, format, &mut values), count, "{text:?}");
            assert_eq!(values, expected, "{text:?}");
        }
        let mut value = [99];
        assert_eq!(scanVersion("3.2", "%u.%u", &mut value), 1);
        assert_eq!(value, [3]);
    }

    #[test]
    fn host_shader_tokens_match_the_current_generated_exports() {
        let exports = include_str!("../webgpu/source/generated_glsl/glsl.glsl.exports.h");
        for (source_name, generated_name) in [
            ("ATLAS_FEATHERED_FILL", GLSL_ATLAS_FEATHERED_FILL),
            ("ATLAS_FEATHERED_STROKE", GLSL_ATLAS_FEATHERED_STROKE),
            (
                "ATLAS_RENDER_TARGET_R32I_ATOMIC_TEXTURE",
                GLSL_ATLAS_RENDER_TARGET_R32I_ATOMIC_TEXTURE,
            ),
            (
                "ATLAS_RENDER_TARGET_R32UI_FRAMEBUFFER_FETCH",
                GLSL_ATLAS_RENDER_TARGET_R32UI_FRAMEBUFFER_FETCH,
            ),
            (
                "ATLAS_RENDER_TARGET_R32UI_PLS_ANGLE",
                GLSL_ATLAS_RENDER_TARGET_R32UI_PLS_ANGLE,
            ),
            (
                "ATLAS_RENDER_TARGET_R8_PLS_EXT",
                GLSL_ATLAS_RENDER_TARGET_R8_PLS_EXT,
            ),
            (
                "ATLAS_RENDER_TARGET_RGBA8_UNORM",
                GLSL_ATLAS_RENDER_TARGET_RGBA8_UNORM,
            ),
            ("BORROWED_COVERAGE_PASS", GLSL_BORROWED_COVERAGE_PASS),
            ("CLEAR_COVERAGE", GLSL_CLEAR_COVERAGE),
            ("CLOCKWISE_FILL", GLSL_CLOCKWISE_FILL),
            (
                "COALESCED_PLS_RESOLVE_AND_TRANSFER",
                GLSL_COALESCED_PLS_RESOLVE_AND_TRANSFER,
            ),
            (
                "DISABLE_SHADER_STORAGE_BUFFERS",
                GLSL_DISABLE_SHADER_STORAGE_BUFFERS,
            ),
            ("DRAW_IMAGE", GLSL_DRAW_IMAGE),
            ("DRAW_IMAGE_MESH", GLSL_DRAW_IMAGE_MESH),
            ("DRAW_IMAGE_RECT", GLSL_DRAW_IMAGE_RECT),
            ("DRAW_INTERIOR_TRIANGLES", GLSL_DRAW_INTERIOR_TRIANGLES),
            ("DRAW_PATH", GLSL_DRAW_PATH),
            (
                "DRAW_RENDER_TARGET_UPDATE_BOUNDS",
                GLSL_DRAW_RENDER_TARGET_UPDATE_BOUNDS,
            ),
            ("ENABLE_FEATHER", GLSL_ENABLE_FEATHER),
            ("ENABLE_INSTANCE_INDEX", GLSL_ENABLE_INSTANCE_INDEX),
            ("ENABLE_BASE_VERTEX", GLSL_ENABLE_BASE_VERTEX),
            ("DS_POLAR_STROKE", GLSL_DS_POLAR_STROKE),
            ("DS_HAIRLINE_STROKE", GLSL_DS_HAIRLINE_STROKE),
            ("ENABLE_KHR_BLEND", GLSL_ENABLE_KHR_BLEND),
            ("FEATHER_ATLAS_BLIT", GLSL_FEATHER_ATLAS_BLIT),
            (
                "FIXED_FUNCTION_COLOR_OUTPUT",
                GLSL_FIXED_FUNCTION_COLOR_OUTPUT,
            ),
            (
                "ENABLE_RENDER_TARGET_BOTTOM_UP",
                GLSL_ENABLE_RENDER_TARGET_BOTTOM_UP,
            ),
            ("OPTIONALLY_FLAT", GLSL_OPTIONALLY_FLAT),
            ("RENDER_MODE_DEPTH_STENCIL", GLSL_RENDER_MODE_DEPTH_STENCIL),
            ("RESOLVE_PLS", GLSL_RESOLVE_PLS),
            (
                "USING_PLS_STORAGE_TEXTURES",
                GLSL_USING_PLS_STORAGE_TEXTURES,
            ),
            ("FlushUniforms", GLSL_FlushUniforms),
            ("atlasRenderTexture", GLSL_atlasRenderTexture),
            ("contourBuffer", GLSL_contourBuffer),
            ("dstColorTexture", GLSL_dstColorTexture),
            ("featherAtlasTexture", GLSL_featherAtlasTexture),
            ("gaussianIntegralTexture", GLSL_gaussianIntegralTexture),
            ("gradTexture", GLSL_gradTexture),
            ("imageTexture", GLSL_imageTexture),
            ("paintAuxBuffer", GLSL_paintAuxBuffer),
            ("pathBuffer", GLSL_pathBuffer),
            ("sourceTexture", GLSL_sourceTexture),
            ("tessVertexTexture", GLSL_tessVertexTexture),
        ] {
            assert!(exports.contains(&format!("#define GLSL_{source_name} \"{generated_name}\"")));
        }
    }

    #[test]
    fn depth_aa_outer_hairline_uses_tessellation() {
        assert!(isTessellationDraw(gpu::DrawType::depthAAOuterHairline));
        assert!(isTessellationDraw(gpu::DrawType::depthAAStrokes));
        assert!(isTessellationDraw(gpu::DrawType::depthStrokes));
        assert!(!isTessellationDraw(gpu::DrawType::imageMesh));
    }

    #[test]
    fn shader_feature_dispatch_matches_the_current_ten_feature_map() {
        let exports = include_str!("../webgpu/source/generated_glsl/glsl.glsl.exports.h");
        let features = [
            ("ENABLE_CLIPPING", gpu::ShaderFeatures::ENABLE_CLIPPING, "N"),
            (
                "ENABLE_CLIP_RECT",
                gpu::ShaderFeatures::ENABLE_CLIP_RECT,
                "AB",
            ),
            (
                "ENABLE_ADVANCED_BLEND",
                gpu::ShaderFeatures::ENABLE_ADVANCED_BLEND,
                "H",
            ),
            ("ENABLE_FEATHER", gpu::ShaderFeatures::ENABLE_FEATHER, "IB"),
            (
                "ENABLE_EVEN_ODD",
                gpu::ShaderFeatures::ENABLE_EVEN_ODD,
                "XC",
            ),
            (
                "ENABLE_NESTED_CLIPPING",
                gpu::ShaderFeatures::ENABLE_NESTED_CLIPPING,
                "DD",
            ),
            (
                "ENABLE_HSL_BLEND_MODES",
                gpu::ShaderFeatures::ENABLE_HSL_BLEND_MODES,
                "GC",
            ),
            ("ENABLE_DITHER", gpu::ShaderFeatures::ENABLE_DITHER, "PB"),
            (
                "ENABLE_MODULATED_IMAGE",
                gpu::ShaderFeatures::ENABLE_MODULATED_IMAGE,
                "GB",
            ),
            (
                "ENABLE_ANGULAR_GRADIENT",
                gpu::ShaderFeatures::ENABLE_ANGULAR_GRADIENT,
                "JE",
            ),
        ];
        assert_eq!(features.len(), gpu::ShaderFeatureCount);
        for (source_name, feature, expected_name) in features {
            assert_eq!(shaderFeatureDefine(feature), expected_name);
            assert!(exports.contains(&format!("#define GLSL_{source_name} \"{expected_name}\"")));
        }
    }

    #[test]
    fn worker_queued_canvas_texture_finalizer_runs_on_its_execution_owner() {
        let commands = Rc::new(RefCell::new(Vec::new()));
        let finalReleaseIngress = Rc::new(RefCell::new(None));
        let finalReleaseWake = std::sync::Arc::new(TestFinalReleaseWake::default());
        let domain = GLExecutionDomain::new(Box::new(CanvasTestProvider {
            commands: Rc::clone(&commands),
            lifecycleIngress: None,
            finalReleaseIngress: Rc::clone(&finalReleaseIngress),
            finalReleaseWake: std::sync::Arc::clone(&finalReleaseWake),
        }));
        let execution = domain.stamp();
        let source = make_rcp(|| TextureGLImpl::new(32, 24, 11, execution.clone()));
        let source: rcp<RiveTexture> = unsafe { static_rcp_cast(source) };
        std::thread::spawn(move || drop(source)).join().unwrap();
        assert_eq!(finalReleaseWake.takePosts(), 1);
        assert!(!commands.borrow().contains(&GLCommand::DeleteTexture(11)));
        execution.withCurrent(|| {});
        assert!(commands.borrow().contains(&GLCommand::DeleteTexture(11)));
        assert!(
            !commands
                .borrow()
                .iter()
                .any(|command| matches!(command, GLCommand::DeleteFramebuffer(_)))
        );
        drop(execution);
        domain.shutdown();
        assert!(finalReleaseIngress.borrow().is_some());
    }
}
