//! Complete mechanical declaration translation of
//! `renderer/src/vulkan/vulkan_shaders.hpp`.
//! Updated through upstream `c14cb2510071bd4cfa08d52ba5cd44d98c362237`.

#![allow(non_camel_case_types)]

use std::ops::Deref;
use std::sync::{RwLock, RwLockReadGuard};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShaderUnavailable {
    UndefinedSourceSymbol,
}

enum ShaderData {
    Undefined,
    Compressed(&'static [u8]),
    Static(&'static [u32]),
    Owned(Box<[u32]>),
}

fn inflate_spirv_words(compressed: &[u8]) -> Result<Box<[u32]>, ShaderUnavailable> {
    use std::io::Read as _;
    let mut decoder = flate2::read::DeflateDecoder::new(compressed);
    let mut bytes = Vec::new();
    decoder
        .read_to_end(&mut bytes)
        .map_err(|_| ShaderUnavailable::UndefinedSourceSymbol)?;
    if bytes.len() % 4 != 0 {
        return Err(ShaderUnavailable::UndefinedSourceSymbol);
    }
    let words = bytes
        .chunks_exact(4)
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect::<Vec<u32>>()
        .into_boxed_slice();
    Ok(words)
}

/// Mutable source `Span<const uint32_t>` global with process lifetime.
pub(crate) struct ShaderSlot {
    words: RwLock<ShaderData>,
}

impl ShaderSlot {
    pub(crate) const fn embedded_compressed(compressed: &'static [u8]) -> Self {
        Self {
            words: RwLock::new(ShaderData::Compressed(compressed)),
        }
    }

    /// Models the pinned header's declaration-only
    /// `init_clockwise_atomic_workaround_vert` symbol. The implementation has
    /// no embedded definition and hotload never assigns it.
    pub(crate) const fn undefined() -> Self {
        Self {
            words: RwLock::new(ShaderData::Undefined),
        }
    }

    pub(crate) fn read(&self) -> Result<ShaderRead<'_>, ShaderUnavailable> {
        loop {
            let guard = self
                .words
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match &*guard {
                ShaderData::Undefined => return Err(ShaderUnavailable::UndefinedSourceSymbol),
                ShaderData::Static(_) | ShaderData::Owned(_) => return Ok(ShaderRead { guard }),
                ShaderData::Compressed(compressed) => {
                    let compressed = *compressed;
                    drop(guard);
                    let mut write_guard = self
                        .words
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if matches!(&*write_guard, ShaderData::Compressed(_)) {
                        let words = inflate_spirv_words(compressed)?;
                        *write_guard = ShaderData::Owned(words);
                    }
                    drop(write_guard);
                }
            }
        }
    }

    pub(super) fn replace(&self, words: &'static [u32]) {
        *self
            .words
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = ShaderData::Static(words);
    }
}

pub(crate) struct ShaderRead<'a> {
    guard: RwLockReadGuard<'a, ShaderData>,
}

impl Deref for ShaderRead<'_> {
    type Target = [u32];

    fn deref(&self) -> &Self::Target {
        match &*self.guard {
            ShaderData::Static(words) => words,
            ShaderData::Owned(words) => words,
            ShaderData::Undefined | ShaderData::Compressed(_) => {
                unreachable!("ShaderRead is only constructed for materialized shader words")
            }
        }
    }
}

// Exact source extern denominator, re-exported from the implementation owner.
pub(crate) use super::vulkan_shaders_impl::{
    color_ramp_frag, color_ramp_vert, draw_atlas_blit_frag, draw_atlas_blit_vert,
    draw_depthstencil_atlas_blit_fixedcolor_frag, draw_depthstencil_atlas_blit_frag,
    draw_depthstencil_atlas_blit_msaa_frag, draw_depthstencil_atlas_blit_noclipdistance_vert,
    draw_depthstencil_atlas_blit_vert,
    draw_depthstencil_image_mesh_fixedcolor_frag,
    draw_depthstencil_image_mesh_frag, draw_depthstencil_image_mesh_msaa_frag,
    draw_depthstencil_image_mesh_noclipdistance_vert, draw_depthstencil_image_mesh_vert,
    draw_depthstencil_path_fixedcolor_frag, draw_depthstencil_path_frag,
    draw_depthstencil_path_msaa_frag, draw_depthstencil_path_noclipdistance_vert,
    draw_depthstencil_path_vert, draw_depthstencil_triangles_nocolor_fixedcolor_frag,
    draw_depthstencil_triangles_nocolor_frag, draw_depthstencil_triangles_nocolor_vert,
    draw_fullscreen_quad_vert, draw_image_mesh_frag, draw_image_mesh_vert,
    draw_input_attachment_frag, draw_interior_triangles_frag, draw_interior_triangles_vert,
    draw_msaa_color_seed_attachment_frag, draw_msaa_resolve_frag, draw_path_frag, draw_path_vert,
    hotload_shaders, render_atlas_fill_frag, render_atlas_stroke_frag, render_atlas_vert,
    tessellate_frag, tessellate_vert,
};

#[cfg(any(not(target_os = "android"), feature = "android-vulkan-atomics"))]
pub(crate) use super::vulkan_shaders_impl::{
    atomic_draw_atlas_blit_fixedcolor_frag, atomic_draw_atlas_blit_frag,
    atomic_draw_atlas_blit_vert, atomic_draw_image_mesh_fixedcolor_frag,
    atomic_draw_image_mesh_frag, atomic_draw_image_mesh_vert,
    atomic_draw_image_rect_fixedcolor_frag, atomic_draw_image_rect_frag,
    atomic_draw_image_rect_vert, atomic_draw_interior_triangles_fixedcolor_frag,
    atomic_draw_interior_triangles_frag, atomic_draw_interior_triangles_vert,
    atomic_draw_path_fixedcolor_frag, atomic_draw_path_frag, atomic_draw_path_vert,
    atomic_resolve_coalesced_frag, atomic_resolve_coalesced_vert, atomic_resolve_fixedcolor_frag,
    atomic_resolve_frag, atomic_resolve_vert, clear_clockwise_atomic_clip_fixedcolor_frag,
    clear_clockwise_atomic_clip_frag, clear_clockwise_atomic_clip_vert,
    draw_clockwise_atomic_atlas_blit_fixedcolor_frag, draw_clockwise_atomic_atlas_blit_frag,
    draw_clockwise_atomic_atlas_blit_vert, draw_clockwise_atomic_borrowed_coverage_frag,
    draw_clockwise_atomic_borrowed_coverage_interior_triangles_frag,
    draw_clockwise_atomic_clip_fixedcolor_frag, draw_clockwise_atomic_clip_frag,
    draw_clockwise_atomic_clip_interior_triangles_fixedcolor_frag,
    draw_clockwise_atomic_clip_interior_triangles_frag,
    draw_clockwise_atomic_image_mesh_fixedcolor_frag, draw_clockwise_atomic_image_mesh_frag,
    draw_clockwise_atomic_image_mesh_vert,
    draw_clockwise_atomic_interior_triangles_fixedcolor_frag,
    draw_clockwise_atomic_interior_triangles_frag, draw_clockwise_atomic_interior_triangles_vert,
    draw_clockwise_atomic_path_fixedcolor_frag, draw_clockwise_atomic_path_frag,
    draw_clockwise_atomic_path_vert, init_clockwise_atomic_workaround_fixedcolor_frag,
    init_clockwise_atomic_workaround_frag, init_clockwise_atomic_workaround_vert,
};

#[cfg(not(target_os = "android"))]
pub(crate) use super::vulkan_shaders_impl::{
    draw_clockwise_atlas_blit_fixedcolor_frag, draw_clockwise_atlas_blit_frag,
    draw_clockwise_atlas_blit_vert, draw_clockwise_clip_fixedcolor_frag, draw_clockwise_clip_frag,
    draw_clockwise_clip_interior_triangles_fixedcolor_frag,
    draw_clockwise_clip_interior_triangles_frag, draw_clockwise_image_mesh_fixedcolor_frag,
    draw_clockwise_image_mesh_frag, draw_clockwise_image_mesh_vert,
    draw_clockwise_interior_triangles_fixedcolor_frag, draw_clockwise_interior_triangles_frag,
    draw_clockwise_interior_triangles_vert, draw_clockwise_path_fixedcolor_frag,
    draw_clockwise_path_frag, draw_clockwise_path_vert,
};

pub(crate) const DECLARED_SHADER_SYMBOL_COUNT: usize = 97;
#[cfg(all(target_os = "android", feature = "android-vulkan-atomics"))]
pub(crate) const TARGET_SHADER_SYMBOL_COUNT: usize = DECLARED_SHADER_SYMBOL_COUNT - 16;
#[cfg(all(target_os = "android", not(feature = "android-vulkan-atomics")))]
pub(crate) const TARGET_SHADER_SYMBOL_COUNT: usize = DECLARED_SHADER_SYMBOL_COUNT - 16 - 44;
#[cfg(not(target_os = "android"))]
pub(crate) const TARGET_SHADER_SYMBOL_COUNT: usize = DECLARED_SHADER_SYMBOL_COUNT;
