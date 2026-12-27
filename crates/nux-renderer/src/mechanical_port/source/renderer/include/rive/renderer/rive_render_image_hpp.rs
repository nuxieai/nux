/*
 * Copyright 2023 Rive
 */

// Mechanical translation of the complete pinned source header
// renderer/include/rive/renderer/rive_render_image.hpp.
// Upstream source revision: 4ac7b32798da0482e441ef09304dc3b480ed3ee5

// /*
//  * Copyright 2023 Rive
//  */
//
// #pragma once
//
// #include "rive/renderer.hpp"
// #include "rive/renderer/texture.hpp"
// #ifdef __EMSCRIPTEN__
// #include <emscripten.h>
// #endif
//
// namespace rive
// {
// class RiveRenderImage : public LITE_RTTI_OVERRIDE(RenderImage, RiveRenderImage)
// {
// public:
//     RiveRenderImage(rcp<gpu::Texture> texture) :
//         RiveRenderImage(texture->width(), texture->height())
//     {
//         resetTexture(std::move(texture));
//     }
//
//     rcp<gpu::Texture> refTexture() const { return m_texture; }
//     gpu::Texture* getTexture() { return m_texture.get(); }
//
// protected:
//     RiveRenderImage(int width, int height)
//     {
//         m_Width = width;
//         m_Height = height;
//     }
//
//     void resetTexture(rcp<gpu::Texture> texture = nullptr)
//     {
//         assert(texture == nullptr || texture->width() == m_Width);
//         assert(texture == nullptr || texture->height() == m_Height);
//         m_texture = std::move(texture);
//     }
//
//     // Used by the android runtime to send m_texture off to the worker thread to
//     // be deleted.
//     gpu::Texture* releaseTexture() { return m_texture.release(); }
//
// private:
//     rcp<gpu::Texture> m_texture;
// };
// } // namespace rive

#![allow(dead_code)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(non_upper_case_globals)]

use crate::mechanical_port::source::include::rive::refcnt_hpp::{
    rcp, static_rcp_cast, RefCntTarget,
};
use crate::mechanical_port::source::include::rive::renderer_hpp::RenderImage;
use crate::mechanical_port::source::include::utils::lite_rtti_hpp::{
    LiteRttiBase, LiteRttiCastFrom, LiteRttiTypeId,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_buffer_hpp::RenderResourceDomain;
use crate::mechanical_port::source::renderer::include::rive::renderer::texture_hpp::Texture;
use core::mem::ManuallyDrop;
use core::ptr::NonNull;
use nux_render_api::Mat2D;
use std::any::Any;
use std::rc::Rc;

// `RiveRenderImage` is declared in namespace `rive`; its texture dependency
// remains the source-shaped `rive::gpu::Texture` owner from texture.hpp.  That
// owner carries immutable dimensions and the process-global resource hash;
// this header deliberately retains one intrusive `rcp<Texture>` rather than
// copying either value into the image.
//
// The C++ base is `LITE_RTTI_OVERRIDE(RenderImage, RiveRenderImage)`, whose
// `RenderImage` base contains `RefCnt<RenderImage>`, the lite-RTTI identity,
// and the protected image metadata. Rust has no base subobjects, so those
// source fields are flattened in declaration order below. The concrete
// `RefCnt<RiveRenderImage>` target preserves the source's virtual destruction
// boundary while retaining the same one-reference owner semantics.
#[repr(C)]
pub struct RiveRenderImage {
    // public LITE_RTTI_OVERRIDE(RenderImage, RiveRenderImage) base:
    // RefCnt<RenderImage> is represented by a concrete target so that the
    // source zero-reference delete reaches this complete derived owner.
    pub(crate) base: RenderImage,

    // private:
    // rcp<gpu::Texture> m_texture;
    // Explicit derived Drop releases this owner before the offset-zero base.
    m_texture: ManuallyDrop<rcp<Texture>>,
}

// SAFETY: the embedded RenderImage base begins at offset zero and its installed
// complete destructor recovers the enclosing RiveRenderImage allocation.
unsafe impl RefCntTarget for RiveRenderImage {
    // RefCnt's inherited ref() operation.
    fn r#ref(&self) {
        RefCntTarget::r#ref(&self.base);
    }

    // RefCnt's inherited unref() operation.
    unsafe fn unref(&self) {
        unsafe { RefCntTarget::unref(&self.base) };
    }
}

impl LiteRttiBase for RiveRenderImage {
    fn canRTTICastTo(&self, id: u32) -> bool {
        self.base.canRTTICastTo(id)
    }
    fn setRttiPredicate(&mut self, predicate: fn(u32) -> bool) {
        self.base.setRttiPredicate(predicate);
    }
}

impl LiteRttiTypeId for RiveRenderImage {
    const LITE_RTTI_TYPE_ID: u32 = RiveRenderImage::LITE_RTTI_TYPE_ID;
}

impl LiteRttiCastFrom<RenderImage> for RiveRenderImage {
    unsafe fn from_base(base: *mut RenderImage) -> *mut Self {
        // repr(C), offset-zero RenderImage base, and the matching stored type
        // ID establish the same checked static_cast used by lite_rtti_cast.
        base.cast()
    }
}

impl RiveRenderImage {
    // constexpr static uint32_t LITE_RTTI_TYPE_ID =
    //     CONST_ID(RiveRenderImage);
    pub const LITE_RTTI_TYPE_ID: u32 =
        crate::mechanical_port::source::include::utils::lite_rtti_hpp::CONST_ID("RiveRenderImage");

    // RiveRenderImage(rcp<gpu::Texture> texture) :
    //     RiveRenderImage(texture->width(), texture->height())
    // {
    //     resetTexture(std::move(texture));
    // }
    /// Constructs an image from a live texture owner.
    ///
    /// # Safety
    /// `texture` must be non-null and point to a live complete `Texture`
    /// allocation. The source constructor reads its dimensions before moving
    /// the owner and has no null branch.
    pub unsafe fn new(mut texture: rcp<Texture>) -> Self {
        // The source dereferences texture before moving it and has no null
        // branch. Keep that quirk and evaluation order at this mechanical
        // boundary; a null rcp is therefore an invalid source call.
        let width = unsafe { (&*texture.get()).width() as i32 };
        let height = unsafe { (&*texture.get()).height() as i32 };
        let mut image = Self::new_with_dimensions(width, height);
        image.resetTexture(texture);
        image
    }

    // rcp<gpu::Texture> refTexture() const { return m_texture; }
    // Returning a cloned rcp performs the source copy-constructor retain.
    pub fn refTexture(&self) -> rcp<Texture> {
        rcp::copy_ctor(&self.m_texture)
    }

    // gpu::Texture* getTexture() { return m_texture.get(); }
    pub fn getTexture(&mut self) -> *mut Texture {
        self.m_texture.get()
    }

    // Inherited RenderImage metadata accessors remain part of the public
    // surface consumed through a RiveRenderImage pointer.
    // int width() const { return m_Width; }
    pub fn width(&self) -> i32 {
        self.base.width()
    }

    // int height() const { return m_Height; }
    pub fn height(&self) -> i32 {
        self.base.height()
    }

    // const Mat2D& uvTransform() const { return m_uvTransform; }
    pub fn uvTransform(&self) -> &Mat2D {
        &self.base.m_uv_transform
    }

    // protected:
    // RiveRenderImage(int width, int height)
    // {
    //     m_Width = width;
    //     m_Height = height;
    // }
    pub(crate) fn new_with_dimensions(width: i32, height: i32) -> Self {
        unsafe fn destroy_complete(base: *mut RenderImage) {
            unsafe { drop(Box::from_raw(base.cast::<RiveRenderImage>())) };
        }
        let mut base = RenderImage::new();
        base.destroy_complete = destroy_complete;
        base.m_canRTTICastTo = Self::can_rtti_cast_to;
        base.m__width = width;
        base.m__height = height;
        Self {
            base,
            m_texture: ManuallyDrop::new(rcp::new()),
        }
    }

    // void resetTexture(rcp<gpu::Texture> texture = nullptr)
    // {
    //     assert(texture == nullptr || texture->width() == m_Width);
    //     assert(texture == nullptr || texture->height() == m_Height);
    //     m_texture = std::move(texture);
    // }
    pub(crate) fn resetTexture(&mut self, texture: rcp<Texture>) {
        if !texture.get().is_null() {
            // C++ performs the comparison after the uint32_t/int usual
            // arithmetic conversion. The cast preserves that source-width
            // comparison, including the signed-dimension quirk.
            debug_assert!(unsafe { (&*texture.get()).width() } == self.base.width() as u32);
            debug_assert!(unsafe { (&*texture.get()).height() } == self.base.height() as u32);
        }
        unsafe { ManuallyDrop::drop(&mut self.m_texture) };
        self.m_texture = ManuallyDrop::new(texture);
    }

    // Rust has no default arguments. This explicit null call is the source
    // `texture = nullptr` path and retains the same nullable rcp state.
    pub(crate) fn resetTextureDefault(&mut self) {
        self.resetTexture(rcp::new());
    }

    // // Used by the android runtime to send m_texture off to the worker thread to
    // // be deleted.
    // gpu::Texture* releaseTexture() { return m_texture.release(); }
    pub(crate) fn releaseTexture(&mut self) -> *mut Texture {
        self.m_texture.release()
    }
}

impl Drop for RiveRenderImage {
    fn drop(&mut self) {
        // Destroy the derived member before the flattened inherited base.
        unsafe { ManuallyDrop::drop(&mut self.m_texture) };
    }
}

/// Immutable product handle for the exact intrusive RiveRenderImage produced
/// by RenderContext image decoding. Cloning this wrapper performs the source
/// rcp retain; it never copies or boxes the complete image allocation.
#[derive(Clone)]
struct AttachedImageExecutionDomain {
    resource_domain: RenderResourceDomain,
    // Retains the actual backend execution owner until after source teardown.
    _domain_guard: Rc<dyn Any>,
    // Optional RAII lease (e.g., adopted Metal texture hazard registration)
    // dropped when the last `RiveRenderImageHandle` clone releases.
    _extra_owner: Option<Rc<dyn Any>>,
}

pub struct RiveRenderImageHandle {
    source: rcp<RiveRenderImage>,
    // Declared after source so image/texture release completes before the
    // backend owner drops. Identity and lifetime are one indivisible edge.
    execution_domain: Rc<std::cell::OnceCell<AttachedImageExecutionDomain>>,
    /// Only decoded or immutable uploaded bitmap images set this to `true`;
    /// canvas-backed and externally adopted writable textures keep it `false`.
    immutable_content: bool,
}

impl RiveRenderImageHandle {
    /// Adopts one exact intrusive RiveRenderImage retain. Defaults to
    /// `immutable_content = false` so canvas-backed or externally adopted
    /// textures are never mistaken for immutable static images; decoded and
    /// immutable uploaded image constructors opt in via
    /// [`Self::with_immutable_content`].
    pub fn from_exact(source: rcp<RiveRenderImage>) -> Option<Self> {
        (!source.get().is_null()).then_some(Self {
            source,
            execution_domain: Rc::new(std::cell::OnceCell::new()),
            immutable_content: false,
        })
    }

    /// Marks whether the underlying texture pixels are immutable for the
    /// lifetime of this image handle.
    pub(crate) fn with_immutable_content(mut self, immutable: bool) -> Self {
        self.immutable_content = immutable;
        self
    }

    /// # Safety
    /// The nonnull source owner must be the offset-zero RiveRenderImage
    /// allocation returned by RenderContext::decodeImage.
    pub(crate) unsafe fn from_source(source: rcp<RenderImage>) -> Option<Self> {
        if source.get().is_null() {
            return None;
        }
        let source = unsafe { static_rcp_cast(source) };
        Self::from_exact(source).map(|h| h.with_immutable_content(true))
    }

    /// Attach the opaque identity and owner of this image's execution domain
    /// together. The consuming builder permits this attachment exactly once.
    pub(crate) fn with_execution_domain(
        self,
        resource_domain: RenderResourceDomain,
        domain_guard: Rc<dyn Any>,
    ) -> Self {
        self.attach_execution_domain_with_owner(resource_domain, domain_guard, None);
        self
    }

    /// Attach the opaque execution domain alongside an optional RAII lease
    /// dropped once the final image handle clone releases.
    pub(crate) fn with_execution_domain_and_owner(
        self,
        resource_domain: RenderResourceDomain,
        domain_guard: Rc<dyn Any>,
        extra_owner: Option<Rc<dyn Any>>,
    ) -> Self {
        self.attach_execution_domain_with_owner(resource_domain, domain_guard, extra_owner);
        self
    }

    /// A deferred canvas image keeps its source identity while the replaying
    /// device attaches its execution owner exactly once. All retained image
    /// wrappers share this cell, including wrappers obtained during recording.
    pub(crate) fn attach_execution_domain(
        &self,
        resource_domain: RenderResourceDomain,
        domain_guard: Rc<dyn Any>,
    ) {
        self.attach_execution_domain_with_owner(resource_domain, domain_guard, None);
    }

    fn attach_execution_domain_with_owner(
        &self,
        resource_domain: RenderResourceDomain,
        domain_guard: Rc<dyn Any>,
        extra_owner: Option<Rc<dyn Any>>,
    ) {
        assert!(
            self.execution_domain
                .set(AttachedImageExecutionDomain {
                    resource_domain,
                    _domain_guard: domain_guard,
                    _extra_owner: extra_owner,
                })
                .is_ok(),
            "image execution domain already attached"
        );
    }

    /// Returns whether this resource was created by the queried execution
    /// domain. An unattached source handle belongs to no product domain.
    pub(crate) fn belongs_to(&self, resource_domain: &RenderResourceDomain) -> bool {
        self.execution_domain
            .get()
            .is_some_and(|attached| attached.resource_domain.same_domain(resource_domain))
    }

    pub(crate) fn source(&self) -> &RiveRenderImage {
        // SAFETY: from_source rejects null and this handle owns a retain.
        unsafe { &*self.source.get() }
    }

    /// Borrows the exact source base only after validating the execution
    /// domain. The borrow cannot outlive this handle and therefore cannot
    /// outlive the bundled lifetime guard.
    pub(crate) fn source_base_for(
        &self,
        resource_domain: &RenderResourceDomain,
    ) -> Option<&RenderImage> {
        self.belongs_to(resource_domain)
            .then(|| &self.source().base)
    }

    pub(crate) fn has_source_texture(&self) -> bool {
        !self.source().refTexture().get().is_null()
    }

    /// Whether this handle is the only owner of its image and the image the
    /// only owner of its texture: no other handle, draw, paint, registry or
    /// canvas import retains either, so rewriting the texture changes nothing
    /// another owner can see. The counts are exact on the renderer's owner
    /// thread, the only thread these resources are used on.
    #[cfg(any(
        all(
            feature = "native-webgpu-experimental",
            target_arch = "wasm32",
            target_os = "unknown"
        ),
        all(feature = "native-vulkan-experimental", target_os = "android")
    ))]
    pub(crate) fn is_sole_owner(&self) -> bool {
        let image = self.source();
        let texture = image.m_texture.get();
        image.base.base.debugging_refcnt() == 1
            && !texture.is_null()
            && unsafe { (*texture).base.debugging_refcnt() } == 1
    }

    /// Borrow the exact `gpu::Texture*` held by the retained source image,
    /// but only inside the execution domain that created it. The pointer
    /// remains valid while this handle is retained. This is the Rust
    /// projection of pinned `RiveRenderImage::getTexture()` used by
    /// `Image:view()` before `ore::Context::wrapRiveTexture()`.
    pub(crate) fn source_texture_for_execution_anchor(
        &self,
        execution_anchor: &Rc<dyn Any>,
    ) -> Option<NonNull<Texture>> {
        let attached = self.execution_domain.get()?;
        if !Rc::ptr_eq(&attached._domain_guard, execution_anchor) {
            return None;
        }
        NonNull::new(self.source().refTexture().get())
    }
}

impl Clone for RiveRenderImageHandle {
    fn clone(&self) -> Self {
        Self {
            source: self.source.clone(),
            execution_domain: self.execution_domain.clone(),
            immutable_content: self.immutable_content,
        }
    }
}

impl nux_render_api::RenderImage for RiveRenderImageHandle {
    fn image_size_state(&self) -> &nux_render_api::RenderImageSizeState {
        &self.source().base.size_state
    }

    fn ore_texture_info(&self) -> Option<nux_ore_metal::context::CanvasTextureInfo> {
        let texture = self.source().refTexture();
        if texture.get().is_null() {
            return None;
        }
        #[cfg(all(
            feature = "native-ore-metal-experimental",
            any(
                target_os = "ios",
                target_os = "macos",
                target_os = "tvos",
                target_os = "visionos"
            )
        ))]
        if let Some(attached) = self.execution_domain.get() {
            if let Some(info) = crate::native_metal::ore_image_texture_info(
                self,
                &attached._domain_guard,
                self.source().width().max(0) as u32,
                self.source().height().max(0) as u32,
            ) {
                return Some(info);
            }
        }
        let retained: Rc<dyn nux_render_api::RenderImage> = Rc::new(self.clone());
        Some(nux_ore_metal::context::CanvasTextureInfo {
            canvas: std::ptr::null_mut(),
            texture: texture.get().cast(),
            width: self.source().width().max(0) as u32,
            height: self.source().height().max(0) as u32,
            owner: Some(Rc::new(retained)),
        })
    }
    fn retain_image(&self) -> Rc<dyn nux_render_api::RenderImage> {
        Rc::new(self.clone())
    }
    fn image_identity(&self) -> usize {
        self.source.get() as usize
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn width(&self) -> u32 {
        self.source().width().max(0) as u32
    }
    fn height(&self) -> u32 {
        self.source().height().max(0) as u32
    }
    fn uv_transform(&self) -> Mat2D {
        *self.source().uvTransform()
    }
    fn has_immutable_content(&self) -> bool {
        self.immutable_content
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical_port::source::include::rive::refcnt_hpp::make_rcp;

    #[test]
    fn image_view_projection_returns_the_retained_source_texture_for_matching_anchor() {
        let texture = make_rcp(|| Texture::new(9, 7));
        let expected = texture.get();
        let image = make_rcp(|| unsafe { RiveRenderImage::new(texture) });
        let anchor: Rc<dyn Any> = Rc::new(());
        let handle = RiveRenderImageHandle::from_exact(image)
            .expect("source image")
            .with_execution_domain(RenderResourceDomain::new(), Rc::clone(&anchor));

        assert_eq!(
            handle
                .source_texture_for_execution_anchor(&anchor)
                .expect("source texture")
                .as_ptr(),
            expected
        );
    }

    #[test]
    fn image_view_projection_rejects_foreign_or_unattached_anchor() {
        let texture = make_rcp(|| Texture::new(9, 7));
        let image = make_rcp(|| unsafe { RiveRenderImage::new(texture) });
        let matching_anchor: Rc<dyn Any> = Rc::new(());
        let foreign_anchor: Rc<dyn Any> = Rc::new(());
        let unattached = RiveRenderImageHandle::from_exact(image.clone()).expect("source image");
        assert!(unattached
            .source_texture_for_execution_anchor(&matching_anchor)
            .is_none());

        let attached = RiveRenderImageHandle::from_exact(image)
            .expect("source image")
            .with_execution_domain(RenderResourceDomain::new(), Rc::clone(&matching_anchor));
        assert!(attached
            .source_texture_for_execution_anchor(&foreign_anchor)
            .is_none());
    }
}
