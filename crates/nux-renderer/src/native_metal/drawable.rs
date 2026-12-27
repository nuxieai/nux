//! Caller-supplied Metal drawable validation, rendering, and presentation.
//!
//! This adapts the external target-texture seam in
//! `renderer/src/metal/render_context_metal_impl.mm:735-781` and the product
//! ordering oracle in
//! `renderer/path_fiddle/fiddle_context_metal.mm:65-84,100-120,186-191`, all
//! pinned at `4ac7b32798da0482e441ef09304dc3b480ed3ee5`. The platform caller
//! retains ownership of acquisition, actor scheduling, and layer policy.

use super::{
    NativeMetalExecutionInventory, NativeMetalFrame, NativeMetalReadback,
    mechanical_render_context::MechanicalRenderContext,
};
use crate::RendererError;
use objc2::Message;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{MTLDrawable, MTLTexture};
use std::cell::RefCell;
use std::ops::{Deref, DerefMut};
use std::rc::Rc;
use std::sync::Arc;

/// One renderer frame retaining the platform caller's presentation owner.
///
/// Deferred replay stores its screen renderer independently of the caller's
/// stack. Retain the same acquired drawable, like the upstream Metal host's
/// current-frame surface, rather than extending a Rust borrow or reacquiring it.
pub struct NativeMetalDrawableFrame {
    frame: NativeMetalFrame,
    drawable: Retained<ProtocolObject<dyn MTLDrawable>>,
    mechanical: Rc<RefCell<MechanicalRenderContext>>,
    restore_texture: Retained<ProtocolObject<dyn MTLTexture>>,
    restore_width: u32,
    restore_height: u32,
}

impl NativeMetalDrawableFrame {
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    pub(super) fn new(
        mechanical: Rc<RefCell<MechanicalRenderContext>>,
        drawable: &ProtocolObject<dyn MTLDrawable>,
        texture: Retained<ProtocolObject<dyn MTLTexture>>,
        restore_texture: Retained<ProtocolObject<dyn MTLTexture>>,
        restore_width: u32,
        restore_height: u32,
        clear_color: u32,
        preserved: bool,
    ) -> Result<Self, RendererError> {
        let (renderer, frame_number, resource_domain) = {
            let mut mechanical_context = mechanical.borrow_mut();
            let width = u32::try_from(texture.width())
                .map_err(|_| RendererError::NativeMetal("drawable width exceeds UInt32".into()))?;
            let height = u32::try_from(texture.height())
                .map_err(|_| RendererError::NativeMetal("drawable height exceeds UInt32".into()))?;
            mechanical_context.replace_target(texture, width, height)?;
            if let Err(error) = mechanical_context.begin_frame_with_load_action(
                clear_color,
                if preserved {
                    super::LoadAction::preserveRenderTarget
                } else {
                    super::LoadAction::clear
                },
            ) {
                if mechanical_context
                    .replace_target(restore_texture, restore_width, restore_height)
                    .is_err()
                {
                    mechanical_context.clear_target_texture();
                }
                return Err(error);
            }
            let context = unsafe {
                std::pin::Pin::get_unchecked_mut(mechanical_context.render_context_mut())
            };
            let renderer = unsafe {
                crate::mechanical_port::source::renderer::include::rive::renderer::rive_renderer_hpp::RiveRenderer::new_from_context(context)
            };
            (
                renderer,
                mechanical_context.current_frame_number(),
                mechanical_context.resource_domain(),
            )
        };
        let frame = NativeMetalFrame {
            mechanical: Rc::clone(&mechanical),
            renderer,
            resource_domain,
            collect_work_metrics: false,
            frame_number,
        };
        Ok(Self {
            frame,
            drawable: drawable.retain(),
            mechanical,
            restore_texture,
            restore_width,
            restore_height,
        })
    }

    /// Encodes `presentDrawable:` onto the coalesced frame command buffer and
    /// commits once without blocking on GPU completion.
    pub fn finish(self) -> Result<NativeMetalExecutionInventory, RendererError> {
        self.finish_with_readback(None)
    }

    /// Encodes optional pixel readback and `presentDrawable:` onto the
    /// coalesced frame command buffer before committing. When `readback` is
    /// `Some`, waits synchronously for GPU completion before returning;
    /// otherwise presentation pipelines asynchronously up to the backend
    /// buffer ring depth.
    pub fn finish_with_readback(
        self,
        readback: Option<&NativeMetalReadback>,
    ) -> Result<NativeMetalExecutionInventory, RendererError> {
        self.finish_with_readback_and_completion(readback, None)
    }

    /// Commits renderer work and schedules presentation, invoking
    /// `on_present_complete` exactly once: synchronously before returning when
    /// `readback` is `Some` or on early pre-commit failure, and on Metal's
    /// asynchronous completion callback thread for pipelined presentation.
    pub fn finish_with_readback_and_completion(
        self,
        readback: Option<&NativeMetalReadback>,
        on_present_complete: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<NativeMetalExecutionInventory, RendererError> {
        self.finish_with_readback_and_callbacks(readback, on_present_complete, None)
    }

    /// Same as `finish_with_readback_and_completion`, additionally invoking
    /// `on_async_failure` if any GPU submission associated with this pipelined
    /// presentation (render, ORE, or presentation) fails asynchronously.
    pub fn finish_with_readback_and_callbacks(
        mut self,
        readback: Option<&NativeMetalReadback>,
        on_present_complete: Option<Box<dyn FnOnce() + Send>>,
        on_async_failure: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<NativeMetalExecutionInventory, RendererError> {
        let inventory = self.frame.finish_present(
            &self.drawable,
            readback,
            on_present_complete,
            on_async_failure,
        )?;
        self.mechanical.borrow_mut().replace_target(
            self.restore_texture.clone(),
            self.restore_width,
            self.restore_height,
        )?;
        Ok(inventory)
    }
}

impl Deref for NativeMetalDrawableFrame {
    type Target = NativeMetalFrame;

    fn deref(&self) -> &Self::Target {
        &self.frame
    }
}

impl DerefMut for NativeMetalDrawableFrame {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.frame
    }
}

impl Drop for NativeMetalDrawableFrame {
    fn drop(&mut self) {
        if self.mechanical.borrow().is_active_frame() {
            self.mechanical.borrow_mut().abandon_frame();
        }
        if !self.mechanical.borrow().target_matches(
            &self.restore_texture,
            self.restore_width,
            self.restore_height,
        ) {
            let mut mechanical = self.mechanical.borrow_mut();
            if mechanical
                .replace_target(
                    self.restore_texture.clone(),
                    self.restore_width,
                    self.restore_height,
                )
                .is_err()
            {
                mechanical.clear_target_texture();
            }
        }
    }
}
