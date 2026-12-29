// Coarsely translated from:
// /Users/levi/dev/oss/rive-runtime/include/rive/renderer.hpp
// /Users/levi/dev/oss/rive-runtime/include/rive/factory.hpp
// /Users/levi/dev/oss/rive-runtime/include/rive/math/vec2d.hpp
// /Users/levi/dev/oss/rive-runtime/src/math/vec2d.cpp
// /Users/levi/dev/rive-rust/tools/golden-runner/recording_renderer.cpp
use std::any::Any;
use std::cell::{Ref, RefCell, RefMut};
use std::fmt::Write;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

mod aabb;
pub mod authored_ore_shader;
pub mod binary_reader;
#[doc(hidden)]
pub mod compact_hash_map;
#[doc(hidden)]
pub mod compact_sort;
mod factory;
pub mod filter_runner;
pub mod layer_mask_mode;
pub use layer_mask_mode::LayerMaskMode;
pub mod line_break;
pub mod line_break_data;
#[cfg(feature = "text-dict-burmese")]
pub mod line_break_dict_burmese;
#[cfg(feature = "text-dict-khmer")]
pub mod line_break_dict_khmer;
#[cfg(feature = "text-dict-lao")]
pub mod line_break_dict_lao;
#[cfg(feature = "text-dict-thai")]
pub mod line_break_dict_thai;
pub mod line_break_dictionary;
#[cfg(feature = "text-dict-compressed")]
pub mod line_break_dictionary_builder;
pub mod model3d_runner;
pub mod nxif;
pub mod paint_outset;
mod routing;
#[cfg(test)]
pub(crate) mod rstb_slice;
pub mod scene3d_runner;
pub mod serialize_ops;
pub mod serialized_replay;
mod serializing;
pub mod shader_asset;
pub mod shader_hook_runner;
pub use aabb::{AABBi16, AABBu16, Aabb, AabbInteger, AabbScalarBounds, IntegerAabb, TypedAabb};
pub use filter_runner::{
    BUILTIN_CSS_FILTER_SHA256, BackdropFilterSpec, ColorMatrix5x4, CssFilterSpec, DropShadowSpec,
    FILTER_SCRATCH_IDLE_EVICT_FRAMES, FILTER_UBO_BYTE_SIZE, FilterGpuCache, FilterPassOutput,
    FilterSurfaceState, GaussianTapSchedule, MAX_FILTER_BLUR_RADIUS_PT, builtin_css_filter_rstb,
    decode_builtin_filter_artifact, estimate_element_filter_retained_bytes, plan_gaussian_schedule,
};
pub use model3d_runner::{
    MAX_SHARED_MODEL3D_GPU_CACHE_BYTES, MODEL3D_UBO_BYTE_SIZE, Model3dAddressMode,
    Model3dFilterMode, Model3dGpuCache, Model3dImageData, Model3dMeshPrimitiveData,
    Model3dPassDraw, Model3dPassParams, Model3dPrimitiveDeformData, Model3dSamplerSpec,
    Model3dSurfaceState, Model3dTextureData, SharedModel3dAssetCache,
    estimate_model_asset_gpu_bytes, shared_model3d_cache_limit,
};
pub use nux_ore_metal::context::FrameDescriptor as OreFrameDescriptor;
pub use nxif::{
    MAX_NXIF_PASS_READS, MAX_NXIF_PASSES, Material3dFlags, MultiPassPlan, NUX_INTERFACE_SECTION,
    NUX_PASS_INPUT_LAYER, NUX_PASS_INPUT_PREV, NUX_PASS_PREV_SUFFIX, NXIF_VERSION_V3,
    NuxFrameUniforms, ShaderGeometryKind, ShaderHookKind, ShaderInterface, ShaderPassSpec,
    ShaderReadFlags, ShaderUniformValue, TextureSlot, UniformField, UniformFieldKind,
    decode_shader_interface, encode_shader_interface, parse_pass_prev_read, plan_multipass_dag,
};
pub use routing::{
    CanvasDomainTag, DeferredCanvasHost, DeferredCanvasHostHandle, DeferredFrameCommitToken,
    DeferredFrameLeases, DeferredFrameProducerGuard, OreContextHandle, RenderCanvasHandle,
    RenderCanvasPool, WeakOreContextHandle, canvas_texture_info, canvas_texture_owner,
    stable_ore_weak, weak_ore_matches,
};
pub use scene3d_runner::{
    CustomMaterialPrepareSpec, CustomMaterialVariantSpec, MAX_SCENE3D_AGGREGATE_GPU_BYTES,
    MAX_SCENE3D_DRAWS_PER_FRAME, MAX_SCENE3D_TARGET_DIMENSION, Material3dPrewarmSpec,
    SCENE3D_DEFORM_UBO_BYTE_SIZE, SCENE3D_INSTANCE_STRIDE, SCENE3D_MIN_DYNAMIC_UBO_ALIGNMENT,
    SCENE3D_SHADOW_MAP_SIZE, SCENE3D_SHADOW_UBO_BYTE_SIZE, SCENE3D_SKIN_STRIDE,
    SCENE3D_UBO_BYTE_SIZE, SCENE3D_UBO_NATIVE_BACKING_MULTIPLIER, SCENE3D_UBO_RING_SLOTS,
    SCENE3D_VERTEX_STRIDE, Scene3dAssetUpload, Scene3dBlendMode, Scene3dGeometryRef,
    Scene3dGpuCache, Scene3dMaterialShader, Scene3dPassDraw, Scene3dPassParams,
    Scene3dSurfaceState, decode_builtin_scene3d_pbr_artifact,
    decode_builtin_scene3d_shadow_artifact, estimate_scene3d_resident_target_bytes,
    estimate_scene3d_target_bytes, estimate_scene3d_target_bytes_with_samples,
    material3d_artifact_supports_deformation, material3d_artifact_supports_instancing,
    resolve_prewarm_ore, scene3d_aligned_ubo_stride, sort_scene3d_draw_indices,
};
pub use serializing::{SerializingFactory, SerializingRenderer};
pub use shader_asset::{RstbTargetProfile, ShaderAssetError, slice_enveloped_rstb, slice_rstb};
pub use shader_hook_runner::{
    DEFAULT_SHARED_SHADER_HOOK_CACHE_CAPACITY, DirectSurfaceBatchDraw,
    MAX_SHADER_AGGREGATE_TARGET_BYTES,
    PAINT_META_BYTE_SIZE, PAINT_VERTEX_STRIDE, PaintGlyphMeta, PaintVertex, ShaderHookDrawGeometry,
    ShaderHookGpuCache, ShaderHookPassOutput, ShaderHookPassParams, ShaderHookSurfaceState,
    ShaderHookTextureBinding, build_paint_quad_vertices, compute_glyph_uv,
    estimate_multipass_target_bytes, geometry_from_params, hook_pipeline_depth_stencil,
    hook_render_pass_depth_attachment, multipass_target_dimensions, notify_pooled_canvas_evicted,
    pack_paint_meta_ubo, pooled_canvas_eviction_epoch, prewarm_builtin_scene3d_shaders,
    prewarm_builtin_scene3d_shaders_for_samples, sweep_dead_canvas_bind_groups,
    sweep_dead_canvas_bind_groups_if_evicted,
};

// C++ owns this counter on Artboard, but its SerializingFactory also advances
// it from the renderer utility layer. The Rust crate split keeps the shared
// counter at their lowest common dependency so both translated owners observe
// the same process-wide frame identity.
static ARTBOARD_DRAW_FRAME_ID: AtomicU64 = AtomicU64::new(0);

#[doc(hidden)]
pub fn artboard_draw_frame_id() -> u64 {
    ARTBOARD_DRAW_FRAME_ID.load(Ordering::Relaxed)
}

#[doc(hidden)]
pub fn increment_artboard_draw_frame_id() {
    ARTBOARD_DRAW_FRAME_ID.fetch_add(1, Ordering::Relaxed);
}

pub type ColorInt = u32;

#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Vec2D {
    pub x: f32,
    pub y: f32,
}

impl Vec2D {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn length_squared(self) -> f32 {
        self.x.mul_add(self.x, self.y * self.y)
    }

    pub fn length(self) -> f32 {
        self.length_squared().sqrt()
    }

    pub fn normalized(self) -> Self {
        let length_squared = self.length_squared();
        let scale = if length_squared > 0.0 {
            1.0 / length_squared.sqrt()
        } else {
            1.0
        };
        self * scale
    }

    /// Normalize this vector and return its previous length.
    pub fn normalize_length(&mut self) -> f32 {
        let length = self.length();
        if length > 0.0 {
            self.x /= length;
            self.y /= length;
        }
        length
    }

    pub fn lerp(a: Self, b: Self, factor: f32) -> Self {
        a + (b - a) * factor
    }

    pub fn transform_dir(point: Self, matrix: Mat2D) -> Self {
        let [xx, yx, xy, yy, _, _] = matrix.0;
        Self::new(
            xx.mul_add(point.x, xy * point.y),
            yx.mul_add(point.x, yy * point.y),
        )
    }

    pub fn transform_mat2d(point: Self, matrix: Mat2D) -> Self {
        let [xx, yx, xy, yy, tx, ty] = matrix.0;
        Self::new(
            tx + xx.mul_add(point.x, xy * point.y),
            ty + yx.mul_add(point.x, yy * point.y),
        )
    }

    pub fn dot(a: Self, b: Self) -> f32 {
        a.x.mul_add(b.x, a.y * b.y)
    }

    pub fn cross(a: Self, b: Self) -> f32 {
        a.x.mul_add(b.y, -(a.y * b.x))
    }

    pub fn scale_and_add(a: Self, b: Self, scale: f32) -> Self {
        Self::new(b.x.mul_add(scale, a.x), b.y.mul_add(scale, a.y))
    }

    pub fn distance(a: Self, b: Self) -> f32 {
        (a - b).length()
    }

    pub fn distance_squared(a: Self, b: Self) -> f32 {
        (a - b).length_squared()
    }
}

impl std::ops::Neg for Vec2D {
    type Output = Self;

    fn neg(self) -> Self::Output {
        Self::new(-self.x, -self.y)
    }
}

impl std::ops::MulAssign<f32> for Vec2D {
    fn mul_assign(&mut self, scale: f32) {
        self.x *= scale;
        self.y *= scale;
    }
}

impl std::ops::DivAssign<f32> for Vec2D {
    fn div_assign(&mut self, scale: f32) {
        self.x /= scale;
        self.y /= scale;
    }
}

impl std::ops::Sub for Vec2D {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        Self::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl std::ops::AddAssign for Vec2D {
    fn add_assign(&mut self, rhs: Self) {
        self.x += rhs.x;
        self.y += rhs.y;
    }
}

impl std::ops::SubAssign for Vec2D {
    fn sub_assign(&mut self, rhs: Self) {
        self.x -= rhs.x;
        self.y -= rhs.y;
    }
}

impl std::ops::Mul<f32> for Vec2D {
    type Output = Self;

    fn mul(self, scale: f32) -> Self::Output {
        Self::new(self.x * scale, self.y * scale)
    }
}

impl std::ops::Mul<Vec2D> for f32 {
    type Output = Vec2D;

    fn mul(self, vector: Vec2D) -> Self::Output {
        vector * self
    }
}

impl std::ops::Div<f32> for Vec2D {
    type Output = Self;

    fn div(self, scale: f32) -> Self::Output {
        Self::new(self.x / scale, self.y / scale)
    }
}

impl std::ops::Add for Vec2D {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        Self::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl std::ops::Index<usize> for Vec2D {
    type Output = f32;

    fn index(&self, index: usize) -> &Self::Output {
        match index {
            0 => &self.x,
            1 => &self.y,
            _ => unreachable!("Vec2D index is outside 0..2"),
        }
    }
}

impl std::hash::Hash for Vec2D {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        // `std::hash<float>` must hash equal signed zeroes alike.
        let bits = |value: f32| if value == 0.0 { 0 } else { value.to_bits() };
        state.write_u32(bits(self.x));
        state.write_u32(bits(self.y));
    }
}

/// Pinned C++ `rive::Fit` values from `include/rive/layout.hpp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Fit {
    Fill = 0,
    Contain = 1,
    Cover = 2,
    FitWidth = 3,
    FitHeight = 4,
    None = 5,
    ScaleDown = 6,
    Layout = 7,
}

impl Fit {
    pub const fn from_u64(value: u64) -> Option<Self> {
        match value {
            0 => Some(Self::Fill),
            1 => Some(Self::Contain),
            2 => Some(Self::Cover),
            3 => Some(Self::FitWidth),
            4 => Some(Self::FitHeight),
            5 => Some(Self::None),
            6 => Some(Self::ScaleDown),
            7 => Some(Self::Layout),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat2D(pub [f32; 6]);

#[inline(always)]
fn map_points_fma(point_lane: f32, matrix_lane: f32, addend_lane: f32) -> f32 {
    point_lane.mul_add(matrix_lane, addend_lane)
}

impl Mat2D {
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub fn has_uniform_scale(self) -> bool {
        self.has_uniform_scale_with_tolerance(1.0 / 4096.0)
    }
    pub fn has_uniform_scale_with_tolerance(self, tolerance: f32) -> bool {
        let [xx, xy, yx, yy, _, _] = self.0;
        let x_length_squared = xx * xx + xy * xy;
        let y_length_squared = yx * yx + yy * yy;
        let column_dot = xx * yx + xy * yy;
        let epsilon = (x_length_squared + y_length_squared) * tolerance;
        (x_length_squared - y_length_squared).abs() <= epsilon && column_dot.abs() <= epsilon
    }

    pub fn transform_point(self, point: Vec2D) -> Vec2D {
        Vec2D::transform_mat2d(point, self)
    }

    /// Exact scalar owner for pinned `Mat2D::determinant`.
    #[doc(hidden)]
    pub fn determinant(self) -> f32 {
        let [xx, yx, xy, yy, _, _] = self.0;
        xx.mul_add(yy, -(xy * yx))
    }

    /// Safe-Rust form of pinned `Mat2D::invert(Mat2D*)`.
    #[doc(hidden)]
    pub fn invert(self) -> Option<Self> {
        let [xx, yx, xy, yy, tx, ty] = self.0;
        let determinant = self.determinant();
        if determinant == 0.0 {
            return None;
        }
        let inverse_determinant = 1.0 / determinant;
        Some(Self([
            yy * inverse_determinant,
            -yx * inverse_determinant,
            -xy * inverse_determinant,
            xx * inverse_determinant,
            xy.mul_add(ty, -(yy * tx)) * inverse_determinant,
            yx.mul_add(tx, -(xx * ty)) * inverse_determinant,
        ]))
    }

    /// Exact out-of-line owner for pinned `Mat2D::mapPoints`.
    ///
    /// This is public only because the renderer's mechanically translated
    /// source owners call the same C++ method across the crate boundary.
    #[doc(hidden)]
    #[inline(never)]
    pub fn map_points(self, destination: &mut [Vec2D], source: &[Vec2D]) {
        assert_eq!(destination.len(), source.len());
        // SAFETY: both slices have the asserted common length and cannot
        // overlap through safe references.
        unsafe {
            self.map_points_raw(destination.as_mut_ptr(), source.as_ptr(), source.len());
        }
    }

    /// Exact in-place form used by pinned `RawPath::addPathBackwards`.
    #[doc(hidden)]
    #[inline(never)]
    pub fn map_points_in_place(self, points: &mut [Vec2D]) {
        // SAFETY: the raw owner loads each odd or pair batch before writing it.
        unsafe { self.map_points_raw(points.as_mut_ptr(), points.as_ptr(), points.len()) };
    }

    #[inline(never)]
    unsafe fn map_points_raw(self, destination: *mut Vec2D, source: *const Vec2D, count: usize) {
        let [scale_x, skew_y, skew_x, scale_y, translate_x, translate_y] = self.0;
        let no_skew = skew_y == 0.0 && skew_x == 0.0;
        let map = |point: Vec2D| {
            if no_skew {
                Vec2D::new(
                    map_points_fma(point.x, scale_x, translate_x),
                    map_points_fma(point.y, scale_y, translate_y),
                )
            } else {
                let skewed_x = map_points_fma(point.y, skew_x, translate_x);
                let skewed_y = map_points_fma(point.x, skew_y, translate_y);
                Vec2D::new(
                    map_points_fma(point.x, scale_x, skewed_x),
                    map_points_fma(point.y, scale_y, skewed_y),
                )
            }
        };

        let mut index = 0;
        if count & 1 != 0 {
            let point = unsafe { *source };
            unsafe { *destination = map(point) };
            index = 1;
        }
        while index < count {
            let first = unsafe { *source.add(index) };
            let second = unsafe { *source.add(index + 1) };
            let mapped_first = map(first);
            let mapped_second = map(second);
            unsafe {
                *destination.add(index) = mapped_first;
                *destination.add(index + 1) = mapped_second;
            }
            index += 2;
        }
    }

    /// Exact scalar translation of pinned
    /// `Mat2D::mapBoundingBox(const Vec2D[], size_t)`.
    ///
    /// Pair-lane initialization/reduction, NaN selection, fused affine
    /// grouping, and translation-after-extrema are all observable parts of
    /// the source algorithm.
    pub fn map_bounding_box(self, points: &[Vec2D]) -> Aabb {
        let [xx, yx, xy, yy, tx, ty] = self.0;
        let no_skew = yx == 0.0 && xy == 0.0;
        let mut mins = [f32::INFINITY; 4];
        let mut maxes = [f32::NEG_INFINITY; 4];
        let mut index = 0;

        if points.len() & 1 != 0 {
            let point = points[0];
            let mapped = if no_skew {
                [xx * point.x, yy * point.y]
            } else {
                [
                    xx.mul_add(point.x, xy * point.y),
                    yy.mul_add(point.y, yx * point.x),
                ]
            };
            mins[0] = mapped[0];
            mins[1] = mapped[1];
            maxes[0] = mapped[0];
            maxes[1] = mapped[1];
            index = 1;
        }

        while index < points.len() {
            let first = points[index];
            let second = points[index + 1];
            let mapped = if no_skew {
                [xx * first.x, yy * first.y, xx * second.x, yy * second.y]
            } else {
                [
                    xx.mul_add(first.x, xy * first.y),
                    yy.mul_add(first.y, yx * first.x),
                    xx.mul_add(second.x, xy * second.y),
                    yy.mul_add(second.y, yx * second.x),
                ]
            };
            for lane in 0..4 {
                // Source order is `simd::min(p, mins)`/`max(p, maxes)`.
                mins[lane] = aabb::simd_min_f32(mapped[lane], mins[lane]);
                maxes[lane] = aabb::simd_max_f32(mapped[lane], maxes[lane]);
            }
            index += 2;
        }

        let min_x = aabb::simd_min_f32(mins[0], mins[2]);
        let min_y = aabb::simd_min_f32(mins[1], mins[3]);
        let max_x = aabb::simd_max_f32(maxes[0], maxes[2]);
        let max_y = aabb::simd_max_f32(maxes[1], maxes[3]);

        // Source deliberately uses extent subtraction so equal infinities and
        // every remaining NaN take the nonfinite/empty normalization branch.
        let bounds = if !(max_x - min_x >= 0.0 && max_y - min_y >= 0.0) {
            Aabb::default()
        } else {
            Aabb::new(min_x + tx, min_y + ty, max_x + tx, max_y + ty)
        };
        debug_assert!(bounds.width() >= 0.0);
        debug_assert!(bounds.height() >= 0.0);
        bounds
    }

    /// Four-corner overload of pinned `Mat2D::mapBoundingBox(const AABB&)`.
    pub fn map_bounds(self, bounds: Aabb) -> Aabb {
        self.map_bounding_box(&[
            Vec2D::new(bounds.min_x, bounds.min_y),
            Vec2D::new(bounds.max_x, bounds.min_y),
            Vec2D::new(bounds.max_x, bounds.max_y),
            Vec2D::new(bounds.min_x, bounds.max_y),
        ])
    }
}

fn multiply_mat2d(lhs: Mat2D, rhs: Mat2D) -> Mat2D {
    let a = lhs.0;
    let b = rhs.0;
    Mat2D([
        a[0].mul_add(b[0], a[2] * b[1]),
        a[1].mul_add(b[0], a[3] * b[1]),
        a[0].mul_add(b[2], a[2] * b[3]),
        a[1].mul_add(b[2], a[3] * b[3]),
        a[0].mul_add(b[4], a[2] * b[5]) + a[4],
        a[1].mul_add(b[4], a[3] * b[5]) + a[5],
    ])
}

/// Align content into a destination frame with pinned Rive fit semantics.
///
/// Direct port of `src/renderer.cpp:7-70`. `alignment` is the two-float
/// `rive::Alignment` value; `Vec2D` is its backend-neutral seam equivalent.
pub fn compute_alignment(
    fit: Fit,
    alignment: Vec2D,
    frame: Aabb,
    content: Aabb,
    scale_factor: f32,
) -> Mat2D {
    compute_alignment_from_origin_size(
        fit,
        alignment,
        Vec2D::new(frame.min_x, frame.min_y),
        Vec2D::new(frame.width(), frame.height()),
        Vec2D::new(content.min_x, content.min_y),
        Vec2D::new(content.width(), content.height()),
        scale_factor,
    )
}

/// `compute_alignment` for callers that already retain bounds as origin and
/// size. This avoids a lossy origin-plus-size-to-maximum round trip.
pub fn compute_alignment_from_origin_size(
    fit: Fit,
    alignment: Vec2D,
    frame_origin: Vec2D,
    frame_size: Vec2D,
    content_origin: Vec2D,
    content_size: Vec2D,
    scale_factor: f32,
) -> Mat2D {
    let x = -content_origin.x - content_size.x * 0.5 - alignment.x * content_size.x * 0.5;
    let y = -content_origin.y - content_size.y * 0.5 - alignment.y * content_size.y * 0.5;

    let (scale_x, scale_y) = match fit {
        Fit::Fill => (frame_size.x / content_size.x, frame_size.y / content_size.y),
        Fit::Contain => {
            let scale = (frame_size.x / content_size.x).min(frame_size.y / content_size.y);
            (scale, scale)
        }
        Fit::Cover => {
            let scale = (frame_size.x / content_size.x).max(frame_size.y / content_size.y);
            (scale, scale)
        }
        Fit::FitHeight => {
            let scale = frame_size.y / content_size.y;
            (scale, scale)
        }
        Fit::FitWidth => {
            let scale = frame_size.x / content_size.x;
            (scale, scale)
        }
        Fit::Layout => (scale_factor, scale_factor),
        Fit::None => (1.0, 1.0),
        Fit::ScaleDown => {
            let scale = (frame_size.x / content_size.x).min(frame_size.y / content_size.y);
            let scale = if scale < 1.0 { scale } else { 1.0 };
            (scale, scale)
        }
    };

    let translation = Mat2D([
        1.0,
        0.0,
        0.0,
        1.0,
        frame_origin.x + frame_size.x * 0.5 + alignment.x * frame_size.x * 0.5,
        frame_origin.y + frame_size.y * 0.5 + alignment.y * frame_size.y * 0.5,
    ]);
    multiply_mat2d(
        multiply_mat2d(translation, Mat2D([scale_x, 0.0, 0.0, scale_y, 0.0, 0.0])),
        Mat2D([1.0, 0.0, 0.0, 1.0, x, y]),
    )
}

/// `src/text/text_engine.cpp` whitespace, excluding no-break spaces.
pub fn is_white_space(character: char) -> bool {
    let character = character as u32;
    character <= u32::from(b' ')
        || matches!(
            character,
            0x0085 | 0x1680 | 0x2028 | 0x2029 | 0x205F | 0x3000
        )
        || (0x2000..=0x200B).contains(&character) && character != 0x2007
}

/// Renderer annotations attached to one shaped glyph run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlyphRunAnnotations {
    pub breaks: Vec<u32>,
    pub joiners: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlyphRunAnnotationError;

impl std::fmt::Display for GlyphRunAnnotationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("shaped glyph run contains an invalid text index")
    }
}

impl std::error::Error for GlyphRunAnnotationError {}

/// Attach pinned line-break and word-joiner annotations to shaped runs.
///
/// Direct port of the post-shape loop in `Font::shapeText`
/// (`src/text/text_engine.cpp`). Each text index addresses `text`; run order
/// and glyph order remain exactly as supplied by the shaping adapter.
pub fn annotate_glyph_runs(
    text: &[char],
    run_text_indices: &[&[u32]],
) -> Result<Vec<GlyphRunAnnotations>, GlyphRunAnnotationError> {
    use line_break::{LineBreak, LineBreakClass, compute_line_breaks, line_break_props};
    // Adapt the public char slice without allocating for typical UI strings.
    let mut inline_unichars = [0u32; 256];
    let mut heap_unichars = Vec::new();
    let unichars = if text.len() <= inline_unichars.len() {
        for (out, character) in inline_unichars.iter_mut().zip(text) {
            *out = u32::from(*character);
        }
        &inline_unichars[..text.len()]
    } else {
        heap_unichars.extend(text.iter().copied().map(u32::from));
        heap_unichars.as_slice()
    };
    let mut inline_breaks = [LineBreak::None; 257];
    let mut heap_breaks = Vec::new();
    let break_count = text.len() + 1;
    if break_count > inline_breaks.len() {
        heap_breaks.resize(break_count, LineBreak::None);
    }
    let line_breaks = if heap_breaks.is_empty() {
        &mut inline_breaks[..break_count]
    } else {
        heap_breaks.as_mut_slice()
    };
    compute_line_breaks(unichars, line_breaks);
    let mut in_word = false;
    let mut annotations = Vec::with_capacity(run_text_indices.len());

    for text_indices in run_text_indices {
        let mut breaks = Vec::with_capacity(text.len() / 4);
        let mut joiners = Vec::with_capacity(text.len() / 4);
        let mut last_offset = u32::MAX;
        for (glyph_index, offset) in text_indices.iter().copied().enumerate() {
            let character = usize::try_from(offset)
                .ok()
                .and_then(|offset| text.get(offset))
                .copied()
                .ok_or(GlyphRunAnnotationError)?;
            if offset == last_offset {
                continue;
            }
            last_offset = offset;
            let glyph_index = u32::try_from(glyph_index).map_err(|_| GlyphRunAnnotationError)?;
            if line_breaks[offset as usize + 1] == LineBreak::Mandatory {
                breaks.push(glyph_index);
                breaks.push(glyph_index);
            }
            if character as u32 >= 0x2060
                && line_break_props(character as u32).cls == LineBreakClass::WJ
            {
                joiners.push(offset);
            }
            if in_word {
                if is_white_space(character) {
                    breaks.push(glyph_index);
                    in_word = false;
                } else if line_breaks[offset as usize] == LineBreak::Allowed
                    && text[offset as usize - 1] != '\u{00AD}'
                {
                    breaks.push(glyph_index);
                    breaks.push(glyph_index);
                }
            } else if !is_white_space(character) {
                breaks.push(glyph_index);
                in_word = true;
            }
        }
        annotations.push(GlyphRunAnnotations { breaks, joiners });
    }

    if let Some((annotation, text_indices)) = annotations.last_mut().zip(run_text_indices.last()) {
        let glyph_count = u32::try_from(text_indices.len()).map_err(|_| GlyphRunAnnotationError)?;
        if in_word {
            annotation.breaks.push(glyph_count);
        } else {
            annotation
                .breaks
                .push(annotation.breaks.last().copied().unwrap_or(0));
            annotation.breaks.push(glyph_count);
        }
    }

    Ok(annotations)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FillRule {
    NonZero = 0,
    EvenOdd = 1,
    Clockwise = 2,
}

/// Contour direction from pinned C++ `rive::PathDirection`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PathDirection {
    Clockwise = 0,
    Counterclockwise = 1,
}

impl PathDirection {
    pub const CW: Self = Self::Clockwise;
    pub const CCW: Self = Self::Counterclockwise;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PathVerb {
    Move = 0,
    Line = 1,
    Quad = 2,
    Cubic = 4,
    Close = 5,
}

pub const PATH_VERB_COUNT: usize = PathVerb::Close as usize + 1;

const fn count_path_verbs(verbs: &[PathVerb]) -> [usize; PATH_VERB_COUNT] {
    let mut counts = [0; PATH_VERB_COUNT];
    let mut index = 0;
    while index < verbs.len() {
        counts[verbs[index] as usize] += 1;
        index += 1;
    }
    counts
}

/// Borrowed geometry for the source `const RawPath&` renderer boundary.
///
/// The owner guarantees that the verb and point arrays are self-consistent.
/// This view neither rebuilds contours nor creates a render-path mutation ID.
#[derive(Debug, Clone, Copy)]
pub struct RawPathRef<'a> {
    verbs: &'a [PathVerb],
    points: &'a [Vec2D],
    verb_counts: [usize; PATH_VERB_COUNT],
}

impl<'a> RawPathRef<'a> {
    pub const fn new(verbs: &'a [PathVerb], points: &'a [Vec2D]) -> Self {
        Self::with_verb_counts(verbs, points, count_path_verbs(verbs))
    }

    /// Borrow an owner's geometry and its matching cached counts.
    /// The caller must supply counts belonging to these exact verb buffers.
    pub const fn with_verb_counts(
        verbs: &'a [PathVerb],
        points: &'a [Vec2D],
        verb_counts: [usize; PATH_VERB_COUNT],
    ) -> Self {
        Self {
            verbs,
            points,
            verb_counts,
        }
    }

    pub const fn verb_count(self, verb: PathVerb) -> usize {
        self.verb_counts[verb as usize]
    }

    pub const fn verbs(self) -> &'a [PathVerb] {
        self.verbs
    }

    pub const fn points(self) -> &'a [Vec2D] {
        self.points
    }

    /// Matches source `RawPath::empty()`, which tests the point array.
    pub const fn empty(self) -> bool {
        self.points.is_empty()
    }
}

static NEXT_RAW_PATH_MUTATION_ID: AtomicU64 = AtomicU64::new(1);

fn next_raw_path_mutation_id() -> u64 {
    NEXT_RAW_PATH_MUTATION_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, Clone)]
pub struct RawPath {
    verbs: Vec<PathVerb>,
    points: Vec<Vec2D>,
    verb_counts: [usize; PATH_VERB_COUNT],
    // Pinned `RawPath` keeps contour construction state separately from its
    // verb and point arrays. Bulk operations intentionally do not infer or
    // update either field.
    last_move_idx: usize,
    contour_open: bool,
    mutation_id: u64,
}

/// Exclusive builder for replacing a [`RawPath`] as one logical mutation.
///
/// The builder only exposes geometry mutators, so a partially rebuilt path
/// cannot be observed or cloned while its mutation identity remains stable.
pub struct RawPathBuilder<'a> {
    raw_path: &'a mut RawPath,
}

impl RawPathBuilder<'_> {
    #[inline]
    pub fn move_to(&mut self, x: f32, y: f32) {
        self.raw_path.move_untracked(Vec2D::new(x, y));
    }

    #[inline]
    pub fn line_to(&mut self, x: f32, y: f32) {
        self.raw_path.line_untracked(Vec2D::new(x, y));
    }

    #[inline]
    pub fn quad_to(&mut self, ox: f32, oy: f32, x: f32, y: f32) {
        self.raw_path
            .quad_untracked(Vec2D::new(ox, oy), Vec2D::new(x, y));
    }

    #[inline]
    pub fn cubic_to(&mut self, ox: f32, oy: f32, ix: f32, iy: f32, x: f32, y: f32) {
        self.raw_path
            .cubic_untracked(Vec2D::new(ox, oy), Vec2D::new(ix, iy), Vec2D::new(x, y));
    }

    #[inline]
    pub fn close(&mut self) {
        self.raw_path.close_untracked();
    }
}

impl PartialEq for RawPath {
    fn eq(&self, other: &Self) -> bool {
        self.verbs == other.verbs && self.points == other.points
    }
}

fn raw_path_simd_bounds(points: &[Vec2D]) -> Aabb {
    let (mut mins, mut maxes, mut index) = if points.len() & 1 != 0 {
        let first = points[0];
        let lanes = [first.x, first.y, first.x, first.y];
        (lanes, lanes, 1)
    } else {
        let lanes = [points[0].x, points[0].y, points[1].x, points[1].y];
        (lanes, lanes, 2)
    };

    while index < points.len() {
        let lanes = [
            points[index].x,
            points[index].y,
            points[index + 1].x,
            points[index + 1].y,
        ];
        for lane in 0..4 {
            // RawPath's source order is `simd::min(mins, pts)` (the opposite
            // argument order from Mat2D::mapBoundingBox's pair fold).
            mins[lane] = aabb::simd_min_f32(mins[lane], lanes[lane]);
            maxes[lane] = aabb::simd_max_f32(maxes[lane], lanes[lane]);
        }
        index += 2;
    }

    Aabb::new(
        aabb::simd_min_f32(mins[0], mins[2]),
        aabb::simd_min_f32(mins[1], mins[3]),
        aabb::simd_max_f32(maxes[0], maxes[2]),
        aabb::simd_max_f32(maxes[1], maxes[3]),
    )
}

impl RawPath {
    /// Upstream bulk deserialization constructor. The stream owns the
    /// self-consistency invariant; do not normalize its verbs or contours.
    pub fn from_verbs_and_points(verbs: Vec<PathVerb>, points: Vec<Vec2D>) -> Self {
        Self {
            verb_counts: count_path_verbs(&verbs),
            verbs,
            points,
            last_move_idx: 0,
            contour_open: false,
            mutation_id: next_raw_path_mutation_id(),
        }
    }

    pub fn new() -> Self {
        Self {
            verbs: Vec::new(),
            points: Vec::new(),
            verb_counts: [0; PATH_VERB_COUNT],
            last_move_idx: 0,
            contour_open: false,
            mutation_id: next_raw_path_mutation_id(),
        }
    }

    /// Identifies the current geometry snapshot, matching C++ `RiveRenderPath` mutation IDs.
    pub fn mutation_id(&self) -> u64 {
        self.mutation_id
    }

    /// Assigns a new identity when this geometry becomes a distinct render-path object.
    pub fn renew_mutation_id(&mut self) {
        self.mark_mutated();
    }

    pub fn verbs(&self) -> &[PathVerb] {
        &self.verbs
    }

    pub fn points(&self) -> &[Vec2D] {
        &self.points
    }

    pub fn as_ref(&self) -> RawPathRef<'_> {
        RawPathRef::with_verb_counts(&self.verbs, &self.points, self.verb_counts)
    }

    pub fn verb_count(&self, verb: PathVerb) -> usize {
        self.verb_counts[verb as usize]
    }

    /// Coarse control-point bounds, matching C++ `RawPath::bounds()`.
    pub fn bounds(&self) -> Option<Aabb> {
        (!self.points.is_empty()).then(|| raw_path_simd_bounds(&self.points))
    }

    /// Exact Bézier extrema bounds, matching C++ `RawPath::preciseBounds()`.
    pub fn precise_bounds(&self) -> Option<Aabb> {
        let mut point_index = 0;
        let mut current = Vec2D::new(0.0, 0.0);
        let mut contour_start = current;
        let mut bounds = None;
        for verb in &self.verbs {
            match verb {
                PathVerb::Move => {
                    current = self.points[point_index];
                    point_index += 1;
                    contour_start = current;
                    include_raw_path_point(&mut bounds, current);
                }
                PathVerb::Line => {
                    current = self.points[point_index];
                    point_index += 1;
                    include_raw_path_point(&mut bounds, current);
                }
                PathVerb::Quad => {
                    let control = self.points[point_index];
                    let end = self.points[point_index + 1];
                    point_index += 2;
                    include_raw_path_point(&mut bounds, current);
                    include_raw_path_point(&mut bounds, end);
                    for t in raw_path_quad_extrema(current.x, control.x, end.x)
                        .into_iter()
                        .chain(raw_path_quad_extrema(current.y, control.y, end.y))
                    {
                        include_raw_path_point(
                            &mut bounds,
                            Vec2D::new(
                                raw_path_quad_value(current.x, control.x, end.x, t),
                                raw_path_quad_value(current.y, control.y, end.y, t),
                            ),
                        );
                    }
                    current = end;
                }
                PathVerb::Cubic => {
                    let outer = self.points[point_index];
                    let inner = self.points[point_index + 1];
                    let end = self.points[point_index + 2];
                    point_index += 3;
                    include_raw_path_point(&mut bounds, current);
                    include_raw_path_point(&mut bounds, end);
                    for t in raw_path_cubic_extrema(current.x, outer.x, inner.x, end.x)
                        .into_iter()
                        .chain(raw_path_cubic_extrema(current.y, outer.y, inner.y, end.y))
                    {
                        include_raw_path_point(
                            &mut bounds,
                            Vec2D::new(
                                raw_path_cubic_value(current.x, outer.x, inner.x, end.x, t),
                                raw_path_cubic_value(current.y, outer.y, inner.y, end.y, t),
                            ),
                        );
                    }
                    current = end;
                }
                PathVerb::Close => current = contour_start,
            }
        }
        bounds
    }

    /// Replaces this path's geometry as one logical mutation.
    ///
    /// C++ `RawPath` does not assign mutation identities while commands are
    /// appended. Its owning `RiveRenderPath` is merely marked dirty and lazily
    /// receives one new identity when a renderer next consumes it. This scoped
    /// builder provides the equivalent contract: it renews the snapshot
    /// identity once, preserves the path allocations, and prevents observers
    /// from seeing the individual command appends.
    #[inline]
    pub fn rebuild(
        &mut self,
        verbs: usize,
        points: usize,
        build: impl FnOnce(&mut RawPathBuilder<'_>),
    ) {
        self.mark_mutated();
        self.verbs.clear();
        self.points.clear();
        self.contour_open = false;
        self.verb_counts.fill(0);
        self.verbs.reserve(verbs);
        self.points.reserve(points);
        build(&mut RawPathBuilder { raw_path: self });
    }

    pub fn rewind(&mut self) {
        self.mark_mutated();
        self.verbs.clear();
        self.points.clear();
        self.contour_open = false;
        self.verb_counts.fill(0);
    }

    /// Pinned `RawPath::reset`: clear geometry and release its allocations.
    /// Like the source, this closes the contour without rewriting the saved
    /// move index.
    pub fn reset(&mut self) {
        self.mark_mutated();
        self.verbs.clear();
        self.verbs.shrink_to_fit();
        self.points.clear();
        self.points.shrink_to_fit();
        self.contour_open = false;
        self.verb_counts.fill(0);
    }

    /// Pinned `RawPath::swap` swaps the geometry vectors and verb counts. Contour
    /// bookkeeping belongs to each destination object and is deliberately not
    /// exchanged.
    pub fn swap(&mut self, other: &mut Self) {
        std::mem::swap(&mut self.verbs, &mut other.verbs);
        std::mem::swap(&mut self.points, &mut other.points);
        std::mem::swap(&mut self.verb_counts, &mut other.verb_counts);
        self.mark_mutated();
        other.mark_mutated();
    }

    pub fn reserve(&mut self, verbs: usize, points: usize) {
        self.verbs.reserve(verbs);
        self.points.reserve(points);
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        self.mark_mutated();
        self.move_untracked(Vec2D::new(x, y));
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        self.mark_mutated();
        self.line_untracked(Vec2D::new(x, y));
    }

    pub fn quad_to(&mut self, ox: f32, oy: f32, x: f32, y: f32) {
        self.mark_mutated();
        self.quad_untracked(Vec2D::new(ox, oy), Vec2D::new(x, y));
    }

    pub fn cubic_to(&mut self, ox: f32, oy: f32, ix: f32, iy: f32, x: f32, y: f32) {
        self.mark_mutated();
        self.cubic_untracked(Vec2D::new(ox, oy), Vec2D::new(ix, iy), Vec2D::new(x, y));
    }

    pub fn close(&mut self) {
        if self.contour_open {
            self.mark_mutated();
            self.close_untracked();
        }
    }

    /// Append a clockwise rectangle, matching the default direction of pinned
    /// C++ `RawPath::addRect`.
    pub fn add_rect(&mut self, bounds: Aabb) {
        self.add_rect_with_direction(bounds, PathDirection::Clockwise);
    }

    /// Append a rectangle in the requested pinned C++ `PathDirection`.
    pub fn add_rect_with_direction(&mut self, bounds: Aabb, direction: PathDirection) {
        self.reserve(6, 5);
        self.move_to(bounds.min_x, bounds.min_y);
        if direction == PathDirection::Clockwise {
            self.line_to(bounds.max_x, bounds.min_y);
            self.line_to(bounds.max_x, bounds.max_y);
            self.line_to(bounds.min_x, bounds.max_y);
        } else {
            self.line_to(bounds.min_x, bounds.max_y);
            self.line_to(bounds.max_x, bounds.max_y);
            self.line_to(bounds.max_x, bounds.min_y);
        }
        self.close();
    }

    /// Append a clockwise four-cubic oval, matching the default direction of
    /// pinned C++ `RawPath::addOval`.
    pub fn add_oval(&mut self, bounds: Aabb) {
        self.add_oval_with_direction(bounds, PathDirection::Clockwise);
    }

    /// Direct translation of pinned C++ `RawPath::addOval`.
    pub fn add_oval_with_direction(&mut self, bounds: Aabb, direction: PathDirection) {
        // https://spencermortensen.com/articles/bezier-circle/
        const C: f32 = 0.5519150244935105707435627_f32;
        const UNIT: [Vec2D; 13] = [
            Vec2D::new(1.0, 0.0),
            Vec2D::new(1.0, C),
            Vec2D::new(C, 1.0),
            Vec2D::new(0.0, 1.0),
            Vec2D::new(-C, 1.0),
            Vec2D::new(-1.0, C),
            Vec2D::new(-1.0, 0.0),
            Vec2D::new(-1.0, -C),
            Vec2D::new(-C, -1.0),
            Vec2D::new(0.0, -1.0),
            Vec2D::new(C, -1.0),
            Vec2D::new(1.0, -C),
            Vec2D::new(1.0, 0.0),
        ];

        let dx = (bounds.min_x + bounds.max_x) * 0.5;
        let dy = (bounds.min_y + bounds.max_y) * 0.5;
        let sx = bounds.width() * 0.5;
        let sy = bounds.height() * 0.5;
        let map = |point: Vec2D| Vec2D::new(point.x * sx + dx, point.y * sy + dy);

        self.reserve(6, 13);
        if direction == PathDirection::Clockwise {
            let start = map(UNIT[0]);
            self.move_to(start.x, start.y);
            for index in (1..=10).step_by(3) {
                let control0 = map(UNIT[index]);
                let control1 = map(UNIT[index + 1]);
                let end = map(UNIT[index + 2]);
                self.cubic_to(control0.x, control0.y, control1.x, control1.y, end.x, end.y);
            }
        } else {
            let start = map(UNIT[12]);
            self.move_to(start.x, start.y);
            for index in (2..=11).rev().step_by(3) {
                let control0 = map(UNIT[index]);
                let control1 = map(UNIT[index - 1]);
                let end = map(UNIT[index - 2]);
                self.cubic_to(control0.x, control0.y, control1.x, control1.y, end.x, end.y);
            }
        }
        self.close();
    }

    /// Direct translation of pinned C++ `RawPath::addPoly`.
    pub fn add_poly(&mut self, points: &[Vec2D], closed: bool) {
        let Some(first) = points.first() else {
            return;
        };
        let capacity = points.len() + usize::from(closed);
        self.reserve(capacity, capacity);
        self.move_to(first.x, first.y);
        for point in &points[1..] {
            self.line_to(point.x, point.y);
        }
        if closed {
            self.close();
        }
    }

    /// Append as pinned `RawPath::addPath(src, nullptr)` when `transform` is
    /// identity, preserving source point bits. Non-identity transforms use the
    /// exact pinned `Mat2D::mapPoints` evaluation.
    pub fn add_path(&mut self, path: &RawPath, transform: Mat2D) {
        let transform = (transform != Mat2D::IDENTITY).then_some(transform);
        self.add_path_impl(path.as_ref(), transform);
    }

    /// Bulk append borrowed geometry as source `RawPath::addPath(src, nullptr)`.
    /// Source point bits and destination contour bookkeeping are unchanged.
    pub fn add_path_view(&mut self, path: RawPathRef<'_>) {
        self.add_path_impl(path, None);
    }

    /// Append as pinned `RawPath::addPath(src, &transform)` with a guaranteed
    /// non-null matrix pointer. This intentionally evaluates `mapPoints` even
    /// when the matrix compares equal to identity.
    pub fn add_path_with_transform(&mut self, path: &RawPath, transform: Mat2D) {
        self.add_path_impl(path.as_ref(), Some(transform));
    }

    fn add_path_impl(&mut self, path: RawPathRef<'_>, transform: Option<Mat2D>) {
        if path.verbs.is_empty() {
            return;
        }
        self.mark_mutated();
        self.verbs.extend_from_slice(path.verbs);
        for (count, source_count) in self.verb_counts.iter_mut().zip(path.verb_counts) {
            *count += source_count;
        }
        if let Some(transform) = transform {
            let initial_point_count = self.points.len();
            self.points.resize(
                initial_point_count + path.points.len(),
                Vec2D::new(0.0, 0.0),
            );
            transform.map_points(&mut self.points[initial_point_count..], path.points);
        } else {
            self.points.extend_from_slice(path.points);
        }
    }

    pub fn add_path_backwards(&mut self, path: &RawPath, transform: Mat2D) {
        let transform = (transform != Mat2D::IDENTITY).then_some(transform);
        self.add_path_backwards_impl(path, transform);
    }

    /// Append backwards as pinned `RawPath::addPathBackwards(src,
    /// &transform)` with a guaranteed non-null matrix pointer. Mapping and
    /// transformed-segment pruning therefore run even for identity.
    pub fn add_path_backwards_with_transform(&mut self, path: &RawPath, transform: Mat2D) {
        self.add_path_backwards_impl(path, Some(transform));
    }

    fn add_path_backwards_impl(&mut self, path: &RawPath, transform: Option<Mat2D>) {
        if path.points.is_empty() {
            return;
        }
        self.mark_mutated();

        let initial_verb_count = self.verbs.len();
        let initial_point_count = self.points.len();
        self.points.reserve(path.points.len());
        self.points.extend(path.points.iter().rev().copied());
        if let Some(transform) = transform {
            transform.map_points_in_place(&mut self.points[initial_point_count..]);
        }

        // Reverse the verbs while moving each close from the end of its
        // original contour to the end of the reversed contour.
        self.verbs.reserve(path.verbs.len());
        self.push_verb(PathVerb::Move);
        let mut closed = false;
        for (index, verb) in path.verbs.iter().enumerate().rev() {
            if *verb == PathVerb::Close {
                debug_assert!(!closed, "a contour may contain only one close verb");
                closed = true;
                continue;
            }

            if *verb == PathVerb::Move && closed {
                self.push_verb(PathVerb::Close);
                closed = false;
            }

            if index == 0 {
                debug_assert_eq!(*verb, PathVerb::Move);
                break;
            }

            self.push_verb(*verb);
        }
        debug_assert!(!closed, "every close verb must have a preceding move verb");

        if transform.is_some() {
            self.prune_empty_segments_from(initial_verb_count, initial_point_count);
        }
    }

    /// Source `RawPath::pruneEmptySegments()` entry point used by the
    /// mechanical `RiveRenderPath` owner. The optional starting offsets are
    /// the exact iterator boundary returned by the C++ append operation.
    pub fn prune_empty_segments(&mut self) {
        self.prune_empty_segments_from(0, 0);
    }

    pub fn prune_empty_segments_from_offsets(&mut self, verb_start: usize, point_start: usize) {
        self.prune_empty_segments_from(verb_start, point_start);
    }

    fn prune_empty_segments_from(&mut self, verb_start: usize, point_start: usize) {
        let mut source_point = point_start;
        let mut destination_verb = verb_start;
        let mut destination_point = point_start;

        for source_verb in verb_start..self.verbs.len() {
            let verb = self.verbs[source_verb];
            let point_count = match verb {
                PathVerb::Move | PathVerb::Line => 1,
                PathVerb::Quad => 2,
                PathVerb::Cubic => 3,
                PathVerb::Close => 0,
            };
            let has_geometry = match verb {
                PathVerb::Move | PathVerb::Close => true,
                PathVerb::Line => self.points[source_point] != self.points[source_point - 1],
                PathVerb::Quad => {
                    self.points[source_point + 1] != self.points[source_point]
                        || self.points[source_point] != self.points[source_point - 1]
                }
                PathVerb::Cubic => {
                    self.points[source_point + 2] != self.points[source_point + 1]
                        || self.points[source_point + 1] != self.points[source_point]
                        || self.points[source_point] != self.points[source_point - 1]
                }
            };

            if has_geometry {
                if source_verb != destination_verb {
                    self.verbs[destination_verb] = verb;
                    for point in 0..point_count {
                        self.points[destination_point + point] = self.points[source_point + point];
                    }
                }
                destination_verb += 1;
                destination_point += point_count;
            } else {
                self.verb_counts[verb as usize] -= 1;
            }
            source_point += point_count;
        }

        self.verbs.truncate(destination_verb);
        self.points.truncate(destination_point);
    }

    #[inline]
    fn inject_implicit_move_if_needed(&mut self) {
        if self.contour_open {
            return;
        }
        let point = if self.points.is_empty() {
            Vec2D::new(0.0, 0.0)
        } else {
            self.points[self.last_move_idx]
        };
        self.move_untracked(point);
    }

    /// Source-owner spelling used by the mechanical renderer path, which must
    /// inject a contour start without publishing an additional public command.
    pub fn inject_implicit_move_if_needed_for_owner(&mut self) {
        self.inject_implicit_move_if_needed();
    }

    pub fn line(&mut self, point: Vec2D) {
        self.line_untracked(point);
    }

    pub fn cubic(&mut self, control0: Vec2D, control1: Vec2D, end: Vec2D) {
        self.cubic_untracked(control0, control1, end);
    }

    #[inline]
    fn push_verb(&mut self, verb: PathVerb) {
        self.verbs.push(verb);
        self.verb_counts[verb as usize] += 1;
    }

    #[inline]
    fn move_untracked(&mut self, point: Vec2D) {
        self.contour_open = true;
        self.last_move_idx = self.points.len();
        self.points.push(point);
        self.push_verb(PathVerb::Move);
    }

    #[inline]
    fn line_untracked(&mut self, point: Vec2D) {
        self.inject_implicit_move_if_needed();
        self.points.push(point);
        self.push_verb(PathVerb::Line);
    }

    #[inline]
    fn quad_untracked(&mut self, control: Vec2D, end: Vec2D) {
        self.inject_implicit_move_if_needed();
        self.points.push(control);
        self.points.push(end);
        self.push_verb(PathVerb::Quad);
    }

    #[inline]
    fn cubic_untracked(&mut self, control0: Vec2D, control1: Vec2D, end: Vec2D) {
        self.inject_implicit_move_if_needed();
        self.points.extend([control0, control1, end]);
        self.push_verb(PathVerb::Cubic);
    }

    #[inline]
    fn close_untracked(&mut self) {
        if self.contour_open {
            self.push_verb(PathVerb::Close);
            self.contour_open = false;
        }
    }

    fn mark_mutated(&mut self) {
        self.mutation_id = next_raw_path_mutation_id();
    }
}

fn include_raw_path_point(bounds: &mut Option<Aabb>, point: Vec2D) {
    match bounds {
        Some(bounds) => bounds.expand_to(point),
        None => {
            let mut first = Aabb::for_expansion();
            first.expand_to(point);
            *bounds = Some(first);
        }
    }
}

fn raw_path_quad_extrema(start: f32, control: f32, end: f32) -> Option<f32> {
    let denominator = start - 2.0 * control + end;
    (denominator != 0.0)
        .then_some((start - control) / denominator)
        .filter(|t| *t > 0.0 && *t < 1.0)
}

fn raw_path_quad_value(start: f32, control: f32, end: f32, t: f32) -> f32 {
    let one_minus_t = 1.0 - t;
    one_minus_t * one_minus_t * start + 2.0 * one_minus_t * t * control + t * t * end
}

fn raw_path_cubic_extrema(start: f32, outer: f32, inner: f32, end: f32) -> Vec<f32> {
    let a = -start + 3.0 * outer - 3.0 * inner + end;
    let b = 2.0 * (start - 2.0 * outer + inner);
    let c = outer - start;
    if a.abs() <= f32::EPSILON {
        return if b.abs() <= f32::EPSILON {
            Vec::new()
        } else {
            let t = -c / b;
            (t > 0.0 && t < 1.0).then_some(t).into_iter().collect()
        };
    }
    let discriminant = b * b - 4.0 * a * c;
    if discriminant < 0.0 {
        return Vec::new();
    }
    let root = discriminant.sqrt();
    [(-b + root) / (2.0 * a), (-b - root) / (2.0 * a)]
        .into_iter()
        .filter(|t| *t > 0.0 && *t < 1.0)
        .collect()
}

fn raw_path_cubic_value(start: f32, outer: f32, inner: f32, end: f32, t: f32) -> f32 {
    let one_minus_t = 1.0 - t;
    one_minus_t * one_minus_t * one_minus_t * start
        + 3.0 * one_minus_t * one_minus_t * t * outer
        + 3.0 * one_minus_t * t * t * inner
        + t * t * t * end
}

impl Default for RawPath {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum BlendMode {
    #[default]
    SrcOver = 3,
    Additive = 12,
    Screen = 14,
    Overlay = 15,
    Darken = 16,
    Lighten = 17,
    ColorDodge = 18,
    ColorBurn = 19,
    HardLight = 20,
    SoftLight = 21,
    Difference = 22,
    Exclusion = 23,
    Multiply = 24,
    Hue = 25,
    Saturation = 26,
    Color = 27,
    Luminosity = 28,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum StrokeJoin {
    #[default]
    Miter = 0,
    Round = 1,
    Bevel = 2,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum StrokeCap {
    #[default]
    Butt = 0,
    Round = 1,
    Square = 2,
}

/// Common parameters describing a path's stroke.
#[derive(Debug, Clone, Copy)]
pub struct StrokeParams {
    pub thickness: f32,
    pub join: StrokeJoin,
    pub cap: StrokeCap,
    pub position: StrokePosition,
}

/// Style used for stroke positioning.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum StrokePosition {
    Inside = 0,
    #[default]
    Center = 1,
    Outside = 2,
}

impl PartialEq for StrokeParams {
    fn eq(&self, other: &Self) -> bool {
        self.thickness.to_bits() == other.thickness.to_bits()
            && self.join == other.join
            && self.cap == other.cap
            && self.position == other.position
    }
}
impl Eq for StrokeParams {}

impl Default for StrokeParams {
    fn default() -> Self {
        Self {
            thickness: 1.0,
            join: StrokeJoin::Miter,
            cap: StrokeCap::Butt,
            position: StrokePosition::Center,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum RenderPaintStyle {
    Stroke,
    #[default]
    Fill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ImageFilter {
    Bilinear = 0,
    Nearest = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ImageWrap {
    Clamp = 0,
    Repeat = 1,
    Mirror = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageSampler {
    pub wrap_x: ImageWrap,
    pub wrap_y: ImageWrap,
    pub filter: ImageFilter,
}

impl ImageSampler {
    pub const LINEAR_CLAMP: Self = Self {
        wrap_x: ImageWrap::Clamp,
        wrap_y: ImageWrap::Clamp,
        filter: ImageFilter::Bilinear,
    };

    pub fn as_key(self) -> u8 {
        self.wrap_x as u8 + (self.wrap_y as u8 * 3) + (self.filter as u8 * 3 * 3)
    }
}

impl Default for ImageSampler {
    fn default() -> Self {
        Self::LINEAR_CLAMP
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RenderBufferType {
    Index = 0,
    Vertex = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RenderBufferFlags {
    None = 0,
    MappedOnceAtInitialization = 1,
}

pub trait RenderBuffer: Any {
    fn as_any(&self) -> &dyn Any;
    fn buffer_type(&self) -> RenderBufferType;
    fn flags(&self) -> RenderBufferFlags;
    fn size_in_bytes(&self) -> usize;
    fn map_mut(&mut self) -> &mut [u8];
    fn unmap(&mut self);
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageMeshInstanceData {
    pub transform: Mat2D,
    pub uv_translate: [f32; 2],
    pub uv_scale: [f32; 2],
    pub opacity: f32,
    pub additiveness: f32,
}
impl Default for ImageMeshInstanceData {
    fn default() -> Self {
        Self {
            transform: Mat2D::IDENTITY,
            uv_translate: [0.0; 2],
            uv_scale: [1.0; 2],
            opacity: 1.0,
            additiveness: 0.0,
        }
    }
}

pub type ImageMeshInstancesHandle = Rc<RefCell<dyn ImageMeshInstances>>;

pub trait ImageMeshInstances: Any {
    fn as_any(&self) -> &dyn Any;
    fn instance_data(&self) -> &[ImageMeshInstanceData];
    fn count(&self) -> usize {
        self.instance_data().len()
    }
    fn edit(&mut self, count: Option<usize>) -> &mut [ImageMeshInstanceData];
    fn end_edit(&mut self);
    fn edit_count(&self) -> usize;
    fn is_editing(&self) -> bool;
}

/// Storage shared by the ordinary, deferred and serializing source owners.
pub struct ImageMeshInstancesStorage {
    data: Vec<ImageMeshInstanceData>,
    edit_count: usize,
    end_edit_count: usize,
}
impl ImageMeshInstancesStorage {
    pub fn new(count: usize) -> Self {
        Self {
            data: vec![ImageMeshInstanceData::default(); count],
            edit_count: 0,
            end_edit_count: 0,
        }
    }
    pub fn instance_data(&self) -> &[ImageMeshInstanceData] {
        &self.data
    }
    pub fn count(&self) -> usize {
        self.data.len()
    }
    pub fn edit_count(&self) -> usize {
        self.edit_count
    }
    pub fn is_editing(&self) -> bool {
        self.edit_count != self.end_edit_count
    }
    pub fn edit(&mut self, count: Option<usize>) -> &mut [ImageMeshInstanceData] {
        if let Some(count) = count {
            self.data.resize(count, ImageMeshInstanceData::default());
        }
        debug_assert_eq!(self.edit_count, self.end_edit_count);
        self.edit_count = self.edit_count.wrapping_add(1);
        &mut self.data
    }
    pub fn end_edit(&mut self) {
        debug_assert_eq!(self.end_edit_count.wrapping_add(1), self.edit_count);
        self.end_edit_count = self.end_edit_count.wrapping_add(1);
    }
}
impl ImageMeshInstances for ImageMeshInstancesStorage {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn instance_data(&self) -> &[ImageMeshInstanceData] {
        self.instance_data()
    }
    fn edit(&mut self, count: Option<usize>) -> &mut [ImageMeshInstanceData] {
        self.edit(count)
    }
    fn end_edit(&mut self) {
        self.end_edit()
    }
    fn edit_count(&self) -> usize {
        self.edit_count()
    }
    fn is_editing(&self) -> bool {
        self.is_editing()
    }
}

pub trait RenderShader: Any {
    fn as_any(&self) -> &dyn Any;
    /// Retain this shader occurrence, as upstream `ref_rcp` does.
    fn retain_shader(&self) -> Rc<dyn RenderShader>;
    /// Stable identity of that occurrence across retained Rust handles.
    fn shader_identity(&self) -> usize;
}

/// One opaque, lookup-owned authored GPU-canvas shader module.
///
/// Each `context:shader` occurrence owns one of these handles. Backends retain
/// their device/domain identity and physical shader module behind this seam.
pub trait RenderGpuCanvasShader: Any {
    fn as_any(&self) -> &dyn Any;
    /// The retained physical ORE module for an authored shader entry.
    fn ore_shader_entry(
        &self,
        _stage: GpuCanvasShaderStage,
        _physical_entry: &str,
    ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
        None
    }
}

/// Backend shader occurrences paired with one [`GpuCanvasPipelinePlan`].
/// Pipeline index ordering is shared with [`GpuCanvasPlan::pipelines`].
#[derive(Clone)]
pub struct GpuCanvasPipelineShaders {
    pub vertex: Arc<dyn RenderGpuCanvasShader>,
    pub fragment: Option<Arc<dyn RenderGpuCanvasShader>>,
}

impl std::fmt::Debug for GpuCanvasPipelineShaders {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GpuCanvasPipelineShaders")
            .field("has_fragment", &self.fragment.is_some())
            .finish_non_exhaustive()
    }
}

/// Per-image tools state. Clones retain the same occurrence; shipping builds
/// carry no state or allocation. The getter-only foreign-image bridge observes
/// raw dimension changes: a reveal restores the saved size, and a later changed
/// raw value resumes live dimensions. A foreign write of the identical raw value
/// cannot be observed through getters alone. Native image owners have immutable
/// decoded dimensions; their retained handles share this state directly.
#[derive(Clone, Debug, Default)]
pub struct RenderImageSizeState {
    #[cfg(feature = "tools")]
    state: std::sync::Arc<std::sync::Mutex<ImageSizeState>>,
}

#[cfg(feature = "tools")]
#[derive(Debug, Default)]
struct ImageSizeState {
    hidden: Option<[u32; 2]>,
    observed: [Option<u32>; 2],
    restored: [Option<u32>; 2],
}

#[cfg(feature = "tools")]
static IMAGE_REVEAL_GENERATION: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[cfg(feature = "tools")]
pub fn render_image_reveal_generation() -> u32 {
    IMAGE_REVEAL_GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

impl RenderImageSizeState {
    #[cfg(feature = "tools")]
    fn visible(&self, axis: usize, raw: u32) -> u32 {
        let mut state = self.state.lock().unwrap();
        if state.observed[axis] != Some(raw) {
            state.restored[axis] = None;
        }
        state.observed[axis] = Some(raw);
        if state.hidden.is_some() {
            0
        } else {
            state.restored[axis].unwrap_or(raw)
        }
    }

    pub fn visible_width(&self, width: u32) -> u32 {
        #[cfg(feature = "tools")]
        {
            self.visible(0, width)
        }
        #[cfg(not(feature = "tools"))]
        {
            width
        }
    }

    pub fn visible_height(&self, height: u32) -> u32 {
        #[cfg(feature = "tools")]
        {
            self.visible(1, height)
        }
        #[cfg(not(feature = "tools"))]
        {
            height
        }
    }

    #[cfg(feature = "tools")]
    pub fn hide_size(&self, width: u32, height: u32) {
        let mut state = self.state.lock().unwrap();
        if state.hidden.is_none() {
            state.hidden = Some([width, height]);
            state.observed[0].get_or_insert(width);
            state.observed[1].get_or_insert(height);
        }
    }

    #[cfg(feature = "tools")]
    pub fn reveal_size(&self) {
        let mut state = self.state.lock().unwrap();
        if let Some(hidden) = state.hidden.take() {
            state.restored = hidden.map(Some);
            IMAGE_REVEAL_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    #[cfg(feature = "tools")]
    pub fn size_hidden(&self) -> bool {
        self.state.lock().unwrap().hidden.is_some()
    }
}

pub trait RenderImage: Any {
    fn image_size_state(&self) -> &RenderImageSizeState;

    #[cfg(feature = "tools")]
    fn hide_size(&self) {
        self.image_size_state()
            .hide_size(self.width(), self.height());
    }

    #[cfg(feature = "tools")]
    fn reveal_size(&self) {
        // Observe any asynchronous size update before restoring the saved size.
        let _ = (self.width(), self.height());
        self.image_size_state().reveal_size();
    }

    #[cfg(feature = "tools")]
    fn size_hidden(&self) -> bool {
        self.image_size_state().size_hidden()
    }

    fn as_any(&self) -> &dyn Any;
    /// Retain the same image occurrence, without decoding or copying it.
    fn retain_image(&self) -> Rc<dyn RenderImage>;
    /// Stable identity of that occurrence across retained Rust handles.
    fn image_identity(&self) -> usize;
    fn deferred_image_id(&self) -> Option<u32> {
        None
    }
    /// Generation paired with [`Self::deferred_image_id`] when backed by a
    /// generational deferred resource table.
    fn deferred_image_generation(&self) -> Option<u32> {
        None
    }
    /// Source `RiveRenderImage` RTTI projection. Foreign images have no GPU
    /// texture; the returned owner keeps a supported texture alive.
    fn ore_texture_info(&self) -> Option<nux_ore_metal::context::CanvasTextureInfo> {
        None
    }
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn uv_transform(&self) -> Mat2D {
        Mat2D::IDENTITY
    }

    /// Whether this image's pixel contents are immutable for the lifetime of
    /// this handle and therefore safe to cache filtered GPU outputs against.
    ///
    /// Defaults to `false` so canvas-backed, writable, or externally-mutated
    /// images (such as `RenderCanvas::render_image()`, GPU canvas outputs, or
    /// adopted video/camera textures) never produce stale cached filter pixels.
    /// Immutable decoded or uploaded bitmap image types opt in explicitly.
    fn has_immutable_content(&self) -> bool {
        false
    }

    /// Install the owner callback used by asynchronously decoded browser
    /// images. Backends whose `decode_image` result is already complete keep
    /// the default: there is no later completion event to report.
    fn set_decoded_async_callback(&mut self, callback: Option<Rc<dyn Fn()>>) {
        drop(callback);
    }
}

/// One entry-point stage in a Rive whole-module shader source container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum GpuCanvasShaderStage {
    Vertex = 0,
    Fragment = 1,
    Compute = 2,
}

/// One authored entry record from a Rive whole-module shader source container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasShaderEntry {
    pub stage: GpuCanvasShaderStage,
    pub logical_entry_point: String,
    pub physical_entry_point: String,
}

/// One resource kind from Rive's frozen `BindingMap` wire schema (unchanged in v3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum GpuCanvasShaderResourceKind {
    UniformBuffer = 0,
    StorageBufferReadOnly = 1,
    StorageBufferReadWrite = 2,
    SampledTexture = 3,
    StorageTexture = 4,
    Sampler = 5,
    ComparisonSampler = 6,
}

/// Texture view dimension reflected into a Rive `BindingMap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum GpuCanvasShaderTextureViewDimension {
    Undefined = 0,
    D1 = 1,
    D2 = 2,
    D2Array = 3,
    Cube = 4,
    CubeArray = 5,
    D3 = 6,
}

/// Texture sample type reflected into a Rive `BindingMap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum GpuCanvasShaderTextureSampleType {
    Undefined = 0,
    Float = 1,
    UnfilterableFloat = 2,
    Depth = 3,
    Sint = 4,
    Uint = 5,
}

/// One decoded row from the mandatory Rive WebGPU `BindingMap` sidecar.
///
/// `backend_slots` is ordered vertex, fragment, compute. `None` preserves
/// Rive's `BindingMap::kAbsent` sentinel without leaking it to callers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasShaderBinding {
    pub group: u8,
    pub binding: u8,
    pub kind: GpuCanvasShaderResourceKind,
    pub stage_mask: u8,
    pub backend_space: u8,
    pub backend_slots: [Option<u16>; 3],
    pub texture_view_dimension: GpuCanvasShaderTextureViewDimension,
    pub texture_sample_type: GpuCanvasShaderTextureSampleType,
    pub texture_multisampled: bool,
    /// Reflected uniform block size; zero means no minimum was supplied.
    pub min_binding_size: u32,
}

/// The authored shader representation requested by a renderer factory.
///
/// WebGPU remains the default. WebGL2 is selected by the exact browser fallback
/// factory. Apple Metal and Vulkan SPIR-V are explicit trusted-native opt-ins.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GpuCanvasShaderProfile {
    #[default]
    WebGpu,
    WebGl2,
    TrustedAppleMetal,
    TrustedVulkanSpirV,
}

/// Opaque authority for one cryptographically authenticated ShaderAsset.
/// Safe callers can carry this proof, but cannot mint or retarget it.
#[derive(Clone, PartialEq, Eq)]
pub struct GpuCanvasShaderProvenance {
    artifact_size: u64,
    artifact_sha256: [u8; 32],
}

impl std::fmt::Debug for GpuCanvasShaderProvenance {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GpuCanvasShaderProvenance")
            .field("artifact_size", &self.artifact_size)
            .finish_non_exhaustive()
    }
}

impl GpuCanvasShaderProvenance {
    /// Mint provenance after an upper layer admitted trusted exporter output.
    ///
    /// # Safety
    ///
    /// The digest and size must describe bytes authenticated according to the
    /// product's trust policy, and the upper layer must establish that their
    /// native shader payload was produced by the trusted compiler/exporter and
    /// is valid for unsafe backend passthrough. Authentication or parsing a
    /// SignedContent header alone is not enough.
    #[doc(hidden)]
    pub const unsafe fn for_verified_artifact_digest_unchecked(
        artifact_size: u64,
        artifact_sha256: [u8; 32],
    ) -> Self {
        Self {
            artifact_size,
            artifact_sha256,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum GpuCanvasShaderInterfaceType {
    Float = 0,
    Float2 = 1,
    Float3 = 2,
    Float4 = 3,
    Sint = 4,
    Sint2 = 5,
    Sint3 = 6,
    Sint4 = 7,
    Uint = 8,
    Uint2 = 9,
    Uint3 = 10,
    Uint4 = 11,
    Bool = 12,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum GpuCanvasShaderInterpolation {
    Perspective = 0,
    Linear = 1,
    Flat = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum GpuCanvasShaderSampling {
    Center = 0,
    Centroid = 1,
    Sample = 2,
    First = 3,
    Either = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum GpuCanvasShaderBuiltin {
    VertexIndex = 0,
    InstanceIndex = 1,
    Position = 2,
    FrontFacing = 3,
    FragDepth = 4,
    SampleIndex = 5,
    SampleMask = 6,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuCanvasShaderInterfaceBinding {
    Location {
        location: u16,
        interpolation: Option<GpuCanvasShaderInterpolation>,
        sampling: Option<GpuCanvasShaderSampling>,
    },
    Builtin(GpuCanvasShaderBuiltin),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasShaderInterfaceVariable {
    pub binding: GpuCanvasShaderInterfaceBinding,
    pub interface_type: GpuCanvasShaderInterfaceType,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasShaderEntryReflection {
    pub stage: GpuCanvasShaderStage,
    pub logical_entry_point: String,
    pub physical_entry_point: String,
    pub workgroup_size: [u32; 3],
    pub inputs: Vec<GpuCanvasShaderInterfaceVariable>,
    pub outputs: Vec<GpuCanvasShaderInterfaceVariable>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasShaderBindingReflection {
    pub group: u8,
    pub binding: u8,
    pub array_count: u16,
    pub min_buffer_size: u64,
}

/// Trusted authored MSL plus the metadata Metal cannot recover safely from a
/// BindingMap alone. Built only by [`GpuCanvasAppleMetalShader::decode`],
/// from the exact artifact bytes a provenance authorizes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasAppleMetalShader {
    source: String,
    entries: Vec<GpuCanvasShaderEntry>,
    bindings: Vec<GpuCanvasShaderBinding>,
    binding_map_bytes: Arc<[u8]>,
    entry_binding_bytes: Arc<[u8]>,
    entry_reflection: Vec<GpuCanvasShaderEntryReflection>,
    binding_reflection: Vec<GpuCanvasShaderBindingReflection>,
    shader_asset_id: u32,
    texture_sampler_pairs: Vec<GpuCanvasShaderTextureSamplerPair>,
    provenance: GpuCanvasShaderProvenance,
}

impl GpuCanvasAppleMetalShader {
    pub fn source(&self) -> &str {
        &self.source
    }
    pub fn entries(&self) -> &[GpuCanvasShaderEntry] {
        &self.entries
    }
    pub fn bindings(&self) -> &[GpuCanvasShaderBinding] {
        &self.bindings
    }
    /// Exact authenticated target-10 bytes consumed by ORE.
    ///
    /// Keep the original append-only row widths and trailing extension data;
    /// reconstructing this blob from decoded rows would lose authenticated
    /// information that older readers intentionally preserve.
    pub fn binding_map_bytes(&self) -> &[u8] {
        &self.binding_map_bytes
    }
    pub fn entry_binding_bytes(&self) -> &[u8] {
        &self.entry_binding_bytes
    }
    pub fn entry_reflection(&self) -> &[GpuCanvasShaderEntryReflection] {
        &self.entry_reflection
    }
    pub fn binding_reflection(&self) -> &[GpuCanvasShaderBindingReflection] {
        &self.binding_reflection
    }
    pub fn shader_asset_id(&self) -> u32 {
        self.shader_asset_id
    }
    pub fn texture_sampler_pairs(&self) -> &[GpuCanvasShaderTextureSamplerPair] {
        &self.texture_sampler_pairs
    }
}

/// Trusted whole-module SPIR-V plus its exact target-13 binding metadata.
///
/// The pinned Vulkan ORE backend selects RSTB target 5 and passes these bytes
/// directly to `vkCreateShaderModule`. It is therefore built only by
/// [`GpuCanvasVulkanSpirVShader::decode`], from the exact artifact bytes a
/// provenance authorizes, like the native Metal representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasVulkanSpirVShader {
    code: Arc<[u8]>,
    entries: Vec<GpuCanvasShaderEntry>,
    bindings: Vec<GpuCanvasShaderBinding>,
    binding_map_bytes: Arc<[u8]>,
    entry_binding_bytes: Arc<[u8]>,
    shader_asset_id: u32,
    texture_sampler_pairs: Vec<GpuCanvasShaderTextureSamplerPair>,
    provenance: GpuCanvasShaderProvenance,
}

impl GpuCanvasVulkanSpirVShader {
    pub fn code(&self) -> &[u8] {
        &self.code
    }

    pub fn entries(&self) -> &[GpuCanvasShaderEntry] {
        &self.entries
    }

    pub fn bindings(&self) -> &[GpuCanvasShaderBinding] {
        &self.bindings
    }

    pub fn binding_map_bytes(&self) -> &[u8] {
        &self.binding_map_bytes
    }
    pub fn entry_binding_bytes(&self) -> &[u8] {
        &self.entry_binding_bytes
    }

    pub fn shader_asset_id(&self) -> u32 {
        self.shader_asset_id
    }

    pub fn texture_sampler_pairs(&self) -> &[GpuCanvasShaderTextureSamplerPair] {
        &self.texture_sampler_pairs
    }
}

/// The authored WGSL module selected by WebGPU from a Rive `ShaderAsset`.
///
/// Rive target 0 stores one source module shared by every entry. Target 16
/// stores the binding metadata that accompanies that exact module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasShader {
    pub source: String,
    pub entries: Vec<GpuCanvasShaderEntry>,
    pub bindings: Vec<GpuCanvasShaderBinding>,
    /// Exact target-16 bytes consumed by the ORE WebGPU module constructor.
    pub binding_map_bytes: Arc<[u8]>,
    pub entry_binding_bytes: Arc<[u8]>,
    pub shader_asset_id: u32,
    pub texture_sampler_pairs: Vec<GpuCanvasShaderTextureSamplerPair>,
}

impl GpuCanvasShader {
    pub fn entry(
        &self,
        stage: GpuCanvasShaderStage,
        logical_entry_point: &str,
    ) -> Option<&GpuCanvasShaderEntry> {
        self.entries
            .iter()
            .find(|entry| entry.stage == stage && entry.logical_entry_point == logical_entry_point)
    }
}

/// One authored texture/sampler pair attached to a backend shader module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuCanvasShaderTextureSamplerPair {
    pub texture_group: u8,
    pub texture_binding: u8,
    pub sampler_group: u8,
    pub sampler_binding: u8,
}

/// Trusted-compiler WebGL2 projection selected from one RSTB ShaderAsset.
///
/// GLSL is stored per entry because each WebGL2 shader module has physical
/// entry point `main`. `sources` and `entries` share index ordering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasWebGl2Shader {
    pub entries: Vec<GpuCanvasShaderEntry>,
    pub sources: Vec<String>,
    pub bindings: Vec<GpuCanvasShaderBinding>,
    pub binding_map_bytes: Arc<[u8]>,
    pub entry_binding_bytes: Arc<[u8]>,
    pub vertex_gl_fixup_bytes: Arc<[u8]>,
    pub fragment_gl_fixup_bytes: Arc<[u8]>,
    pub shader_asset_id: u32,
    pub texture_sampler_pairs: Vec<GpuCanvasShaderTextureSamplerPair>,
}

impl GpuCanvasWebGl2Shader {
    pub fn source_for_entry(&self, entry_index: usize) -> Option<&str> {
        self.sources.get(entry_index).map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuCanvasShaderArtifact {
    WebGpu(GpuCanvasShader),
    WebGl2(GpuCanvasWebGl2Shader),
    TrustedAppleMetal(GpuCanvasAppleMetalShader),
    TrustedVulkanSpirV(GpuCanvasVulkanSpirVShader),
}

impl GpuCanvasShaderArtifact {
    pub fn entries(&self) -> &[GpuCanvasShaderEntry] {
        match self {
            Self::WebGpu(shader) => &shader.entries,
            Self::WebGl2(shader) => &shader.entries,
            Self::TrustedAppleMetal(shader) => shader.entries(),
            Self::TrustedVulkanSpirV(shader) => shader.entries(),
        }
    }

    pub fn bindings(&self) -> &[GpuCanvasShaderBinding] {
        match self {
            Self::WebGpu(shader) => &shader.bindings,
            Self::WebGl2(shader) => &shader.bindings,
            Self::TrustedAppleMetal(shader) => shader.bindings(),
            Self::TrustedVulkanSpirV(shader) => shader.bindings(),
        }
    }
}

/// The exact logical/physical entry pair selected by one authored pipeline
/// stage. Bare shader descriptors select the first declaration of that stage;
/// named descriptors retain both names so the renderer can reject stale or
/// mismatched records before creating a backend object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasShaderEntrySelection {
    pub logical_entry_point: String,
    pub physical_entry_point: String,
}

/// One uniform binding produced by an authored GPU-canvas frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasUniformBuffer {
    pub group: u32,
    pub binding: u32,
    pub bytes: Vec<u8>,
}

/// One vertex attribute in an authored GPU-canvas pipeline layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasVertexAttribute {
    pub shader_location: u32,
    pub offset: u64,
    pub format: String,
}

/// One vertex-buffer layout in an authored GPU-canvas pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasVertexLayout {
    pub stride: u64,
    pub step_mode: String,
    pub attributes: Vec<GpuCanvasVertexAttribute>,
}

/// One vertex buffer bound by an authored GPU-canvas render pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasVertexBuffer {
    pub slot: u32,
    pub bytes: Vec<u8>,
}

/// One index buffer and format selected by an authored render pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasIndexBuffer {
    pub bytes: Vec<u8>,
    pub format: String,
}

/// One uploaded region retained by an authored GPU texture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasTextureUpload {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub mip_level: u32,
    pub array_layer: u32,
    pub bytes_per_row: u32,
    pub rows_per_image: u32,
}

/// Cloneable occurrence token that ties a backend texture sidecar to the Lua
/// `GPUTexture` that owns it.
#[derive(Clone, Default)]
pub struct GpuCanvasResourceLifetime(Arc<()>);

impl GpuCanvasResourceLifetime {
    pub fn new() -> Self {
        Self(Arc::new(()))
    }

    pub fn downgrade(&self) -> std::sync::Weak<()> {
        Arc::downgrade(&self.0)
    }
}

impl std::fmt::Debug for GpuCanvasResourceLifetime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("GpuCanvasResourceLifetime(..)")
    }
}

impl PartialEq for GpuCanvasResourceLifetime {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for GpuCanvasResourceLifetime {}

/// One sampled texture view bound by an authored GPU-canvas pass.
#[derive(Clone)]
pub struct GpuCanvasTextureBinding {
    /// Stable identity of the authored `GPUTexture` occurrence. Attachment
    /// and sampled views with the same id must resolve to one backend texture.
    pub resource_id: u64,
    pub lifetime: GpuCanvasResourceLifetime,
    pub group: u32,
    pub binding: u32,
    pub width: u32,
    pub height: u32,
    pub depth_or_array_layers: u32,
    pub format: String,
    pub texture_type: String,
    pub render_target: bool,
    pub sample_count: u32,
    pub mip_level_count: u32,
    pub view_dimension: String,
    pub base_mip_level: u32,
    pub mip_level_count_in_view: u32,
    pub base_array_layer: u32,
    pub array_layer_count: u32,
    pub uploads: Vec<GpuCanvasTextureUpload>,
    /// Exact renderer image retained by `Image:view()`. Authored GPUTexture
    /// bindings leave this empty and continue to use their upload snapshot.
    pub external_image: Option<Rc<dyn RenderImage>>,
}

impl std::fmt::Debug for GpuCanvasTextureBinding {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GpuCanvasTextureBinding")
            .field("resource_id", &self.resource_id)
            .field("lifetime", &self.lifetime)
            .field("group", &self.group)
            .field("binding", &self.binding)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("depth_or_array_layers", &self.depth_or_array_layers)
            .field("format", &self.format)
            .field("texture_type", &self.texture_type)
            .field("render_target", &self.render_target)
            .field("sample_count", &self.sample_count)
            .field("mip_level_count", &self.mip_level_count)
            .field("view_dimension", &self.view_dimension)
            .field("base_mip_level", &self.base_mip_level)
            .field("mip_level_count_in_view", &self.mip_level_count_in_view)
            .field("base_array_layer", &self.base_array_layer)
            .field("array_layer_count", &self.array_layer_count)
            .field("uploads", &self.uploads)
            .field("has_external_image", &self.external_image.is_some())
            .finish()
    }
}

impl PartialEq for GpuCanvasTextureBinding {
    fn eq(&self, other: &Self) -> bool {
        self.resource_id == other.resource_id
            && self.lifetime == other.lifetime
            && self.group == other.group
            && self.binding == other.binding
            && self.width == other.width
            && self.height == other.height
            && self.depth_or_array_layers == other.depth_or_array_layers
            && self.format == other.format
            && self.texture_type == other.texture_type
            && self.render_target == other.render_target
            && self.sample_count == other.sample_count
            && self.mip_level_count == other.mip_level_count
            && self.view_dimension == other.view_dimension
            && self.base_mip_level == other.base_mip_level
            && self.mip_level_count_in_view == other.mip_level_count_in_view
            && self.base_array_layer == other.base_array_layer
            && self.array_layer_count == other.array_layer_count
            && self.uploads == other.uploads
            && match (&self.external_image, &other.external_image) {
                (None, None) => true,
                (Some(left), Some(right)) => Rc::ptr_eq(left, right),
                _ => false,
            }
    }
}

impl Eq for GpuCanvasTextureBinding {}

/// One sampler bound by an authored GPU-canvas pass.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuCanvasSamplerBinding {
    pub group: u32,
    pub binding: u32,
    pub min_filter: String,
    pub mag_filter: String,
    pub mipmap_filter: String,
    pub address_mode_u: String,
    pub address_mode_v: String,
    pub address_mode_w: String,
    pub compare: Option<String>,
    pub lod_min_clamp: f32,
    pub lod_max_clamp: f32,
    pub max_anisotropy: u16,
}

/// Blend state for one color target in the backend-neutral pipeline contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasBlendState {
    pub src_color: String,
    pub dst_color: String,
    pub color_op: String,
    pub src_alpha: String,
    pub dst_alpha: String,
    pub alpha_op: String,
}

/// One authored color-target declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasColorTarget {
    pub format: String,
    pub write_mask: String,
    pub blend: Option<GpuCanvasBlendState>,
}

/// One authored stencil face.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasStencilFace {
    pub compare: String,
    pub fail_op: String,
    pub depth_fail_op: String,
    pub pass_op: String,
}

/// Authored depth/stencil state carried to the wgpu pipeline.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuCanvasDepthStencilState {
    pub format: String,
    pub depth_compare: String,
    pub depth_write_enabled: bool,
    pub depth_bias: i32,
    pub depth_bias_slope_scale: f32,
    pub depth_bias_clamp: f32,
    pub stencil_front: GpuCanvasStencilFace,
    pub stencil_back: GpuCanvasStencilFace,
    pub stencil_read_mask: u32,
    pub stencil_write_mask: u32,
}

/// Pipeline state that is not encoded in shader modules or vertex layouts.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuCanvasPipelineState {
    pub color_targets: Vec<GpuCanvasColorTarget>,
    pub depth_stencil: Option<GpuCanvasDepthStencilState>,
    pub cull_mode: String,
    pub winding: String,
    pub topology: String,
    pub sample_count: u32,
}

impl Default for GpuCanvasPipelineState {
    fn default() -> Self {
        Self {
            color_targets: vec![GpuCanvasColorTarget {
                format: "rgba8unorm".into(),
                write_mask: "rgba".into(),
                blend: None,
            }],
            depth_stencil: None,
            cull_mode: "none".into(),
            winding: "ccw".into(),
            topology: "triangle-list".into(),
            sample_count: 1,
        }
    }
}

/// Dynamic pass state retained at the draw site.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuCanvasPassState {
    pub viewport: Option<[f32; 4]>,
    pub scissor_rect: Option<[u32; 4]>,
    pub stencil_reference: u32,
    pub blend_color: [f64; 4],
}

impl Default for GpuCanvasPassState {
    fn default() -> Self {
        Self {
            viewport: None,
            scissor_rect: None,
            stencil_reference: 0,
            blend_color: [0.0; 4],
        }
    }
}

/// Indexed draw arguments. When absent, the legacy non-indexed fields on
/// [`GpuCanvasPlan`] describe the draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasIndexedDraw {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
}

/// One texture view selected as a render-pass attachment. `Canvas` denotes
/// the receiving GPUCanvas presentation texture; `Texture` retains an
/// authored external texture view, including its stable resource identity.
#[derive(Debug, Clone, PartialEq)]
pub enum GpuCanvasAttachmentView {
    Canvas,
    Texture(GpuCanvasTextureBinding),
}

/// One authored render-pass color attachment.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuCanvasColorAttachment {
    pub view: GpuCanvasAttachmentView,
    pub resolve_target: Option<GpuCanvasAttachmentView>,
    pub load_op: String,
    pub store_op: String,
    pub clear_color: [f64; 4],
}

/// One authored render-pass depth/stencil attachment.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuCanvasDepthStencilAttachment {
    pub view: GpuCanvasAttachmentView,
    pub depth_load_op: String,
    pub depth_store_op: String,
    pub depth_clear_value: f32,
}

/// One draw occurrence in an authored render pass. Dynamic state is captured
/// at the draw site so repeated draws can change it independently.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuCanvasDrawCommand {
    /// Index into [`GpuCanvasPlan::pipelines`] for the complete pipeline and
    /// resource snapshot effective at this draw.
    pub pipeline_index: u32,
    pub vertex_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_instance: u32,
    pub indexed_draw: Option<GpuCanvasIndexedDraw>,
    pub pass_state: GpuCanvasPassState,
}

/// One authored render pass. Each draw selects its retained pipeline/resource
/// snapshot through [`GpuCanvasDrawCommand::pipeline_index`].
#[derive(Debug, Clone, PartialEq)]
pub struct GpuCanvasRenderPass {
    pub label: Option<String>,
    pub color_attachments: Vec<GpuCanvasColorAttachment>,
    pub depth_stencil_attachment: Option<GpuCanvasDepthStencilAttachment>,
    pub draws: Vec<GpuCanvasDrawCommand>,
}

/// One immutable pipeline and resource snapshot used by a canvas submission.
///
/// Several passes and draws may select the same entry. This mirrors the
/// retained pipeline/resource objects in `lua_gpu.cpp` without exposing
/// backend objects through the render-plan seam.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuCanvasPipelinePlan {
    pub vertex_entry: Option<GpuCanvasShaderEntrySelection>,
    pub fragment_entry: Option<GpuCanvasShaderEntrySelection>,
    pub uniform_buffers: Vec<GpuCanvasUniformBuffer>,
    pub vertex_layouts: Vec<GpuCanvasVertexLayout>,
    pub vertex_buffers: Vec<GpuCanvasVertexBuffer>,
    pub index_buffer: Option<GpuCanvasIndexBuffer>,
    pub texture_bindings: Vec<GpuCanvasTextureBinding>,
    pub sampler_bindings: Vec<GpuCanvasSamplerBinding>,
    pub pipeline_state: GpuCanvasPipelineState,
}

/// Backend-neutral result of the explicit direct-host GPU-canvas program utility.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuCanvasPlan {
    pub vertex_entry: Option<GpuCanvasShaderEntrySelection>,
    pub fragment_entry: Option<GpuCanvasShaderEntrySelection>,
    pub width: u32,
    pub height: u32,
    pub clear_color: [f64; 4],
    pub vertex_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_instance: u32,
    pub uniform_buffers: Vec<GpuCanvasUniformBuffer>,
    pub vertex_layouts: Vec<GpuCanvasVertexLayout>,
    pub vertex_buffers: Vec<GpuCanvasVertexBuffer>,
    pub index_buffer: Option<GpuCanvasIndexBuffer>,
    pub indexed_draw: Option<GpuCanvasIndexedDraw>,
    pub texture_bindings: Vec<GpuCanvasTextureBinding>,
    pub sampler_bindings: Vec<GpuCanvasSamplerBinding>,
    pub pipeline_state: GpuCanvasPipelineState,
    pub pass_state: GpuCanvasPassState,
    /// Pipeline/resource snapshots referenced by explicit render-pass draws.
    /// Empty denotes the legacy single-pipeline fields above.
    pub pipelines: Vec<GpuCanvasPipelinePlan>,
    /// Explicit authored pass stream. An empty vector denotes the legacy
    /// single-pass fields above for backwards-compatible callers.
    pub render_passes: Vec<GpuCanvasRenderPass>,
}

/// A render factory cannot turn an authored GPU-canvas plan into an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCanvasError {
    message: String,
}

impl GpuCanvasError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn unsupported() -> Self {
        Self::new("render factory does not support imported GPU-canvas images")
    }
}

impl std::fmt::Display for GpuCanvasError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for GpuCanvasError {}

/// One exact authored-shader lookup, ready immediately on synchronous
/// backends or completed by WebGPU's asynchronous validation scope.
///
/// Pinned C++ `buildShaderEntries` returns false when `makeShaderModule`
/// fails, so the shader lookup produces no Lua values
/// (`src/lua/renderer/lua_gpu.cpp:519-656`). This adapter keeps that factory
/// result intact on browser WebGPU, whose physical validation result is a
/// promise rather than a synchronous return value.
pub enum GpuCanvasShaderLoad {
    Ready(Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError>),
    Pending(
        Pin<
            Box<
                dyn Future<Output = Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError>>
                    + 'static,
            >,
        >,
    ),
}

impl GpuCanvasShaderLoad {
    pub async fn resolve(self) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        match self {
            Self::Ready(result) => result,
            Self::Pending(future) => future.await,
        }
    }
}

/// A renderer adapter could not decode encoded image bytes into a render image.
///
/// Image codecs and backend limits are adapter-specific, so this error deliberately
/// does not expose a renderer dialect. Callers can recover by fixing the source bytes,
/// choosing another adapter, or retrying a later frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageDecodeError;

impl std::fmt::Display for ImageDecodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("render factory could not decode image")
    }
}

impl std::error::Error for ImageDecodeError {}

/// Factory-owned encoded font data validated by the runtime's HarfBuzz port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedFont {
    bytes: Arc<Vec<u8>>,
}

impl DecodedFont {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn into_bytes(self) -> Arc<Vec<u8>> {
        self.bytes
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FontDecodeError;

impl std::fmt::Display for FontDecodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("render factory could not decode font")
    }
}

impl std::error::Error for FontDecodeError {}

/// Backend-independent implementation of pinned `Factory::decodeFont`.
/// Factories call this shared owner so renderer adapters do not duplicate the
/// exact HarfRust validation and byte-retention behavior.
pub fn decode_font_bytes(data: &[u8]) -> Result<DecodedFont, FontDecodeError> {
    factory::decode_font(data)
}

/// Decode an owned font allocation without copying its byte buffer.
pub fn decode_font_owned_bytes(data: Vec<u8>) -> Result<DecodedFont, FontDecodeError> {
    factory::decode_font_owned(data)
}

pub trait RenderPaint: Any {
    fn as_any(&self) -> &dyn Any;
    fn style(&mut self, style: RenderPaintStyle);
    fn color(&mut self, value: ColorInt);
    fn thickness(&mut self, value: f32);
    fn join(&mut self, value: StrokeJoin);
    fn cap(&mut self, value: StrokeCap);
    /// Unsupported backends retain the upstream default no-op.
    fn stroke_position(&mut self, _value: StrokePosition) {}
    fn feather(&mut self, value: f32);
    /// Only used with srcOver. Unsupported paints retain the source no-op.
    fn additiveness(&mut self, _value: f32) {}
    fn blend_mode(&mut self, value: BlendMode);
    fn shader(&mut self, shader: Option<&dyn RenderShader>);
    fn shader_transform(&mut self, transform: Mat2D);
    fn invalidate_stroke(&mut self);
    fn stroke(&mut self, params: &StrokeParams) {
        self.style(RenderPaintStyle::Stroke);
        self.thickness(params.thickness);
        self.join(params.join);
        self.cap(params.cap);
        self.stroke_position(params.position);
    }
    fn modulated_image(
        &mut self,
        _image: Option<&dyn RenderImage>,
        _sampler: ImageSampler,
        _transform: Mat2D,
    ) {
    }
}

pub trait RenderPath: Any {
    fn as_any(&self) -> &dyn Any;
    /// Mutable counterpart to source `lite_rtti_cast<RenderPath*>`, used by
    /// concrete renderer extensions that are intentionally not virtual API.
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn rewind(&mut self);
    fn reserve(&mut self, _verbs: usize, _points: usize) {}
    fn fill_rule(&mut self, value: FillRule);
    fn add_render_path(&mut self, path: &dyn RenderPath, transform: Mat2D);
    /// Alias-safe spelling of upstream `addRenderPath(this, transform)`.
    ///
    /// Rust cannot soundly pass an immutable reference to a path while that
    /// same path is mutably borrowed as the destination, so implementations
    /// snapshot their own source geometry before appending it.
    fn add_render_path_self(&mut self, transform: Mat2D);
    // Upstream RenderPath's default is empty; RiveRenderPath overrides it.
    fn add_render_path_backwards(&mut self, _path: &dyn RenderPath, _transform: Mat2D) {}
    /// The caller must supply a valid path with no zero-length segments.
    fn add_raw_path(&mut self, path: RawPathRef<'_>);
    /// Upstream RenderPath::addUntrustedRawPath: prune a copy of authored geometry.
    fn add_untrusted_raw_path(&mut self, path: &RawPath) {
        let mut sanitized = path.clone();
        sanitized.prune_empty_segments();
        self.add_raw_path(sanitized.as_ref());
    }
    fn move_to(&mut self, x: f32, y: f32);
    fn line_to(&mut self, x: f32, y: f32);
    fn cubic_to(&mut self, ox: f32, oy: f32, ix: f32, iy: f32, x: f32, y: f32);
    fn close(&mut self);
}

pub trait Renderer {
    /// Multiply the current target by mask coverage; unsupported renderers leave it unmasked.
    fn apply_layer_mask(
        &mut self,
        _mask: Option<&dyn RenderImage>,
        _sampler: ImageSampler,
        _mode: LayerMaskMode,
    ) {
    }
    /// Source default for non-Rive renderers; UV transforms are intentionally
    /// unsupported here, exactly as in upstream's default implementation.
    #[allow(clippy::too_many_arguments)]
    fn draw_image_mesh_instanced(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uv_coords: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        instances: Option<&ImageMeshInstancesHandle>,
    ) {
        let Some(instances) = instances else { return };
        let instances = instances.borrow();
        for instance in instances.instance_data() {
            self.save();
            self.transform(instance.transform);
            self.draw_image_mesh_with_additiveness(
                image,
                sampler,
                vertices,
                uv_coords,
                indices,
                vertex_count,
                index_count,
                BlendMode::SrcOver,
                instance.opacity,
                instance.additiveness,
            );
            self.restore();
        }
    }
    fn save(&mut self);
    fn restore(&mut self);
    fn transform(&mut self, transform: Mat2D);

    /// Direct port of pinned `Renderer::translate` (`src/renderer.cpp:72-75`).
    fn translate(&mut self, tx: f32, ty: f32) {
        self.transform(Mat2D([1.0, 0.0, 0.0, 1.0, tx, ty]));
    }

    /// Direct port of pinned `Renderer::scale` (`src/renderer.cpp:77-80`).
    fn scale(&mut self, sx: f32, sy: f32) {
        self.transform(Mat2D([sx, 0.0, 0.0, sy, 0.0, 0.0]));
    }

    /// Direct port of pinned `Renderer::rotate` (`src/renderer.cpp:82-88`).
    fn rotate(&mut self, radians: f32) {
        let sin = radians.sin();
        let cos = radians.cos();
        self.transform(Mat2D([cos, sin, -sin, cos, 0.0, 0.0]));
    }

    fn draw_path(&mut self, path: &dyn RenderPath, paint: &dyn RenderPaint);
    fn clip_path(&mut self, path: &dyn RenderPath);
    // Not implementable on every backend; source defaults to doing nothing.
    fn clip_stroke(&mut self, _path: &dyn RenderPath, _params: &StrokeParams) {}
    fn draw_image(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
    );
    #[allow(clippy::too_many_arguments)]
    fn draw_image_mesh(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uv_coords: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend_mode: BlendMode,
        opacity: f32,
    );
    fn modulate_opacity(&mut self, opacity: f32);

    /// Multiply subsequent draws by a color, scoped by save/restore. With
    /// `replace`, set the color instead. Upstream defaults to no operation.
    fn modulate_color(&mut self, _color: ColorInt, _replace: bool) {}

    fn draw_image_with_additiveness(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
        _additiveness: f32,
    ) {
        self.draw_image(image, sampler, blend_mode, opacity);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_image_mesh_with_additiveness(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uv_coords: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend_mode: BlendMode,
        opacity: f32,
        _additiveness: f32,
    ) {
        self.draw_image_mesh(
            image,
            sampler,
            vertices,
            uv_coords,
            indices,
            vertex_count,
            index_count,
            blend_mode,
            opacity,
        );
    }

    /// Reports the renderer's current transform (CTM), if the renderer tracks
    /// one. Needed when a draw has to be re-issued through a different
    /// renderer that does not share this one's state.
    fn current_transform(&self) -> Option<Mat2D> {
        None
    }

    /// Reports the opacity accumulated by `modulate_opacity()`, if the
    /// renderer tracks it. The companion to `current_transform()`: a draw
    /// re-issued through a fresh renderer starts at opacity 1, so an enclosing
    /// `modulate_opacity()` scope has to be carried across by hand.
    fn current_modulated_opacity(&self) -> Option<f32> {
        None
    }

    /// Reports whether any `clip_path()` or `clip_stroke()` is currently active
    /// on the renderer's save stack, if the renderer tracks it.
    fn has_active_clip(&self) -> Option<bool> {
        None
    }
}

/// One active 2D frame targeting a renderer-owned offscreen canvas.
///
/// This is the Rust ownership translation of the `RiveRenderer` allocated by
/// pinned `ScriptedCanvas::beginFrame()`. Finishing consumes the frame because
/// the source renderer is invalid immediately after the canvas flush.
pub trait RenderCanvasFrame: Renderer {
    fn renderer(&mut self) -> &mut dyn Renderer;
    fn finish(self: Box<Self>) -> Result<(), RenderCanvasError>;

    /// Finish into a host-owned command buffer instead of submitting a new one.
    ///
    /// # Safety
    /// A nonnull command buffer must belong to this canvas's backend/context
    /// and remain valid through recording. The host must submit it and retain
    /// the context and referenced resources until GPU completion. Frame serials
    /// must describe that submission and genuinely completed prior work.
    unsafe fn finish_with_resources(
        self: Box<Self>,
        resources: RenderCanvasFlushResources,
    ) -> Result<(), RenderCanvasError> {
        if resources != RenderCanvasFlushResources::default() {
            return Err(RenderCanvasError::new(
                "this canvas frame does not accept host GPU resources",
            ));
        }
        self.finish()
    }

    /// Flushes and suspends this offscreen canvas pass so a nested offscreen
    /// canvas or direct GPU pass can execute on the same context while keeping
    /// this frame's `Renderer` save/transform/clip stack alive.
    fn suspend_pass(&mut self) -> Result<(), RenderCanvasError> {
        Err(RenderCanvasError::new(
            "this canvas frame does not support mid-frame suspend",
        ))
    }

    /// Reopens a suspended offscreen canvas pass preserving its prior pixels.
    fn resume_pass(&mut self) -> Result<(), RenderCanvasError> {
        Err(RenderCanvasError::new(
            "this canvas frame does not support mid-frame resume",
        ))
    }
}

/// HostFrameSink::canvasFlushResources without the canvas-owned target.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenderCanvasFlushResources {
    pub external_command_buffer: *mut core::ffi::c_void,
    pub current_frame_number: u64,
    pub safe_frame_number: u64,
}

/// Requested canvas-frame policy, mirroring `HostFrameSink::FrameMode`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenderCanvasFrameMode {
    pub msaa_sample_count: u32,
    pub disable_raster_ordering: bool,
    pub clockwise_fill_override: bool,
    /// Analytic stroke coverage, effective only with one depth/stencil sample.
    pub inkbleed: bool,
    /// Preserve existing render-target pixels (`LoadAction::preserveRenderTarget`)
    /// instead of clearing on frame begin (used for mid-canvas preserve-resume).
    pub preserve_render_target: bool,
}

/// A texture-backed 2D canvas that is also exposed as a normal render image.
///
/// Direct public-seam counterpart of pinned `gpu::RenderCanvas`: the image and
/// render target share one backend texture, while the backend keeps both
/// concrete owners opaque.
pub trait RenderCanvas: std::any::Any {
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn is_backed(&self) -> bool;
    fn render_image(&self) -> Rc<dyn RenderImage>;
    /// Source native-canvas projection; deferred canvases instead route the
    /// typed retained owner through their session's canvas-ID provider.
    fn ore_texture_info(&self) -> Option<nux_ore_metal::context::CanvasTextureInfo> {
        self.render_image().ore_texture_info()
    }
    fn begin_frame(
        &mut self,
        clear_color: ColorInt,
    ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
        self.begin_frame_with_mode(clear_color, RenderCanvasFrameMode::default())
    }
    /// HostFrameSink::FrameMode, selected before any screen frame is begun.
    fn begin_frame_with_mode(
        &mut self,
        clear_color: ColorInt,
        mode: RenderCanvasFrameMode,
    ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError>;
}

/// A render factory could not create or submit an exact offscreen canvas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderCanvasError {
    message: String,
}

impl RenderCanvasError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn unsupported() -> Self {
        Self::new("render factory does not support RenderCanvas")
    }
}

impl std::fmt::Display for RenderCanvasError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RenderCanvasError {}

trait PersistentFactoryAccess {
    fn with_factory(&self, callback: &mut dyn FnMut(&mut dyn Factory));
    fn try_with_factory(&self, callback: &mut dyn FnMut(&mut dyn Factory)) -> bool;
}

struct PersistentFactoryCell<F> {
    factory: RefCell<F>,
}

impl<F: Factory + 'static> PersistentFactoryAccess for PersistentFactoryCell<F> {
    fn with_factory(&self, callback: &mut dyn FnMut(&mut dyn Factory)) {
        callback(&mut *self.factory.borrow_mut());
    }

    fn try_with_factory(&self, callback: &mut dyn FnMut(&mut dyn Factory)) -> bool {
        let Ok(mut factory) = self.factory.try_borrow_mut() else {
            return false;
        };
        callback(&mut *factory);
        true
    }
}

/// An owned, stable-identity renderer factory suitable for retained scripting
/// contexts.
///
/// Clones are lightweight proxies for the same concrete factory. Each factory
/// operation borrows the underlying object only for that operation, so a
/// scripting callback can safely reach the same factory without lifetime
/// erasure or independently manufactured mutable references.
pub struct PersistentFactory<F> {
    access: Rc<PersistentFactoryCell<F>>,
}

impl<F> Clone for PersistentFactory<F> {
    fn clone(&self) -> Self {
        Self {
            access: Rc::clone(&self.access),
        }
    }
}

impl<F> PersistentFactory<F> {
    pub fn new(factory: F) -> Self {
        Self {
            access: Rc::new(PersistentFactoryCell {
                factory: RefCell::new(factory),
            }),
        }
    }

    pub fn borrow(&self) -> Ref<'_, F> {
        self.access.factory.borrow()
    }

    pub fn try_borrow(&self) -> Result<Ref<'_, F>, core::cell::BorrowError> {
        self.access.factory.try_borrow()
    }

    pub fn borrow_mut(&self) -> RefMut<'_, F> {
        self.access.factory.borrow_mut()
    }
}

/// Type-erased retained handle shared by one scripting VM and its factory
/// proxies.
#[derive(Clone)]
pub struct PersistentFactoryContext {
    access: Rc<dyn PersistentFactoryAccess>,
    identity: *const (),
}

/// Non-owning identity token for a [`PersistentFactoryContext`].
///
/// Matches a later context if and only if the original factory allocation is
/// still alive and identical (`Weak::upgrade` + `Rc::ptr_eq`), preventing both
/// pointer-address ABA reuse and unintended lifetime extension.
#[derive(Clone)]
pub struct PersistentFactoryWeak {
    access: std::rc::Weak<dyn PersistentFactoryAccess>,
}

impl PersistentFactoryWeak {
    pub fn matches(&self, ctx: &PersistentFactoryContext) -> bool {
        self.access
            .upgrade()
            .is_some_and(|live| Rc::ptr_eq(&live, &ctx.access))
    }

    pub fn ptr_eq_live(&self, other: &Self) -> bool {
        self.access
            .upgrade()
            .zip(other.access.upgrade())
            .is_some_and(|(a, b)| Rc::ptr_eq(&a, &b))
    }

    pub fn is_alive(&self) -> bool {
        self.access.upgrade().is_some()
    }
}

impl PersistentFactoryContext {
    pub fn identity(&self) -> *const () {
        self.identity
    }

    pub fn downgrade(&self) -> PersistentFactoryWeak {
        PersistentFactoryWeak {
            access: Rc::downgrade(&self.access),
        }
    }

    pub fn with_factory<R>(&self, callback: impl FnOnce(&mut dyn Factory) -> R) -> R {
        let mut callback = Some(callback);
        let mut result = None;
        self.access.with_factory(&mut |factory| {
            let callback = callback
                .take()
                .expect("persistent factory callback executes exactly once");
            result = Some(callback(factory));
        });
        result.expect("persistent factory callback executes exactly once")
    }

    /// Runs `callback` on the concrete factory if it is not currently borrowed,
    /// returning `None` instead of panicking on a conflicting borrow.
    pub fn try_with_factory<R>(&self, callback: impl FnOnce(&mut dyn Factory) -> R) -> Option<R> {
        let mut callback = Some(callback);
        let mut result = None;
        let ran = self.access.try_with_factory(&mut |factory| {
            if let Some(callback) = callback.take() {
                result = Some(callback(factory));
            }
        });
        if ran { result } else { None }
    }
}

/// The longest side every renderer can hold, what GL guarantees on ES3 and
/// WebGL2. A factory with no device to ask answers this.
pub const GUARANTEED_TEXTURE_SIZE: u32 = 2048;

pub trait Factory {
    fn supports_layer_mask(&self) -> bool {
        false
    }
    /// The longest side this factory's device can give a texture.
    fn max_texture_size(&self) -> u32 {
        GUARANTEED_TEXTURE_SIZE
    }
    fn make_image_mesh_instances(&mut self, count: usize) -> ImageMeshInstancesHandle {
        Rc::new(RefCell::new(ImageMeshInstancesStorage::new(count)))
    }
    /// Return the stable owned context used by scripting VMs, when this
    /// factory is a [`PersistentFactory`] proxy.
    fn persistent_context(&self) -> Option<PersistentFactoryContext> {
        None
    }

    /// Monotonic submission-frame identifier when this factory tracks frame
    /// submission boundaries (`None` for stateless or mock factories).
    ///
    /// Remains constant throughout a single submission (across multiple scene
    /// draws, nested components, or backdrop/interleaved passes) and advances
    /// only once the prior submission has been sealed/flushed so cross-frame
    /// `RenderPath::rewind()` and paint recycling never mutate in-flight
    /// resources.
    fn render_frame_id(&self) -> Option<u64> {
        None
    }

    /// Source `RenderContext::renderContext()` returns itself. A persistent
    /// proxy uses this predicate to return its own retained identity, avoiding
    /// a self-owning cycle on the concrete Rust factory.
    fn is_render_context(&self) -> bool {
        false
    }

    fn ore(&mut self) -> Option<OreContextHandle> {
        None
    }

    fn render_context(&mut self) -> Option<PersistentFactoryContext> {
        None
    }

    fn deferred_canvas_host(&mut self) -> Option<DeferredCanvasHostHandle> {
        None
    }

    /// A host that can hand out an offscreen frame to draw into, used by
    /// features that rasterize into a texture rather than to the screen (an
    /// artboard caching itself as a bitmap). A recording session doubles as
    /// one, which is the default.
    ///
    /// Kept separate from `deferred_canvas_host()` on purpose: that one
    /// answers "content is being recorded for a later replay", and the
    /// scripting layer keys canvas allocation and frame handling off it. A
    /// renderer that draws immediately can serve this hook, but must not
    /// answer that one.
    fn canvas_content_host(&mut self) -> Option<DeferredCanvasHostHandle> {
        self.deferred_canvas_host()
    }

    /// Called after replayed ORE passes, before the renderer draws again.
    /// Backends without shared mutable graphics state no-op.
    fn scrub_state_after_ore(&mut self) {}

    fn make_render_buffer(
        &mut self,
        buffer_type: RenderBufferType,
        flags: RenderBufferFlags,
        size_in_bytes: usize,
    ) -> Box<dyn RenderBuffer>;
    fn make_linear_gradient(
        &mut self,
        sx: f32,
        sy: f32,
        ex: f32,
        ey: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader>;
    fn make_radial_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader>;
    fn make_angular_gradient(
        &mut self,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        assert_eq!(colors.len(), stops.len());
        let count = colors.len().min(1);
        self.make_linear_gradient(0.0, 0.0, 1.0, 0.0, &colors[..count], &stops[..count])
    }
    fn make_render_path(&mut self, raw_path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath>;

    /// Build the pinned nonzero clockwise rectangle-path helper.
    ///
    /// Direct port of `src/factory.cpp:15-20`; the default keeps the pinned
    /// nonvirtual behavior layered on the adapter-specific raw-path constructor.
    fn make_render_path_from_aabb(&mut self, bounds: Aabb) -> Box<dyn RenderPath> {
        factory::make_render_path_from_aabb(self, bounds)
    }

    fn make_empty_render_path(&mut self) -> Box<dyn RenderPath>;
    fn make_render_paint(&mut self) -> Box<dyn RenderPaint>;
    fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError>;

    /// Returns `true` when this factory can upload pre-decoded premultiplied
    /// RGBA8 pixels directly with the same texture format and mipmap policy as
    /// [`Self::decode_image`].
    ///
    /// Deferred replay checks this before parallelizing CPU image decoding
    /// across worker threads so custom/callback/mock factories keep receiving
    /// raw encoded bytes via [`Self::decode_image`].
    fn supports_decoded_rgba8_upload(&self) -> bool {
        false
    }

    /// Upload tightly-packed premultiplied RGBA8 pixels with the exact texture
    /// format and mipmap policy used by [`Self::decode_image`].
    fn upload_decoded_rgba8_image(
        &mut self,
        _width: u32,
        _height: u32,
        _pixels: &[u8],
    ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        Err(ImageDecodeError)
    }

    /// Allocate the exact renderer-owned image/target pair used by the pinned
    /// Lua `Canvas` binding. Zero extents are handled by that binding and never
    /// reach this seam.
    fn make_render_canvas(
        &mut self,
        _width: u32,
        _height: u32,
    ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
        Err(RenderCanvasError::unsupported())
    }

    /// Render-context adapters return a device-free source canvas shell.
    /// A generic Factory is not a RenderContext and has no canvas constructor;
    /// never substitute eager make_render_canvas allocation here.
    fn make_deferred_render_canvas(
        &mut self,
        _width: u32,
        _height: u32,
    ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
        Err(RenderCanvasError::unsupported())
    }

    /// Install a shell canvas's backing on this replay device, once. A
    /// factory without canvas support leaves the shell unbacked.
    fn ensure_canvas_backing(&mut self, _canvas: &RenderCanvasHandle) {}

    /// Validate the exact renderer-owned image occurrence used by pinned
    /// `Image:view`. Every authored GPU-texture binding made from the cached
    /// view retains the returned owner.
    fn make_gpu_canvas_image_view(
        &mut self,
        _image: Rc<dyn RenderImage>,
    ) -> Result<Rc<dyn RenderImage>, GpuCanvasError> {
        Err(GpuCanvasError::new(
            "Image:view() not supported on this backend",
        ))
    }

    /// Validate and take ownership of encoded font bytes.
    ///
    /// Direct port of pinned `Factory::decodeFont` (`src/factory.cpp:22-29`).
    /// HarfRust is the project's verified HarfBuzz port, and the owned byte
    /// snapshot supplies the backend views that C++ retains through `HBFont`.
    fn decode_font(&mut self, data: &[u8]) -> Result<DecodedFont, FontDecodeError> {
        factory::decode_font(data)
    }

    fn decode_font_owned(&mut self, data: Vec<u8>) -> Result<DecodedFont, FontDecodeError> {
        factory::decode_font_owned(data)
    }

    fn gpu_canvas_shader_profile(&self) -> GpuCanvasShaderProfile {
        GpuCanvasShaderProfile::WebGpu
    }

    /// Parse, validate, and materialize one fresh authored shader occurrence
    /// in this factory's backend/device domain.
    fn make_gpu_canvas_shader(
        &mut self,
        _shader: &GpuCanvasShader,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        Err(GpuCanvasError::unsupported())
    }

    /// Begin one per-lookup physical shader creation. Native factories inherit
    /// the immediate C++-shaped result; browser WebGPU overrides this because
    /// `popErrorScope()` is asynchronous.
    fn load_gpu_canvas_shader(&mut self, shader: &GpuCanvasShader) -> GpuCanvasShaderLoad {
        GpuCanvasShaderLoad::Ready(self.make_gpu_canvas_shader(shader))
    }

    /// Materialize the exact artifact selected by this factory's authored
    /// shader profile. Existing factories retain their WGSL-only surface;
    /// trusted native artifacts require an explicit override.
    fn make_gpu_canvas_shader_artifact(
        &mut self,
        shader: &GpuCanvasShaderArtifact,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        match shader {
            GpuCanvasShaderArtifact::WebGpu(shader) => self.make_gpu_canvas_shader(shader),
            GpuCanvasShaderArtifact::WebGl2(_) => Err(GpuCanvasError::unsupported()),
            GpuCanvasShaderArtifact::TrustedAppleMetal(_) => Err(GpuCanvasError::unsupported()),
            GpuCanvasShaderArtifact::TrustedVulkanSpirV(_) => Err(GpuCanvasError::unsupported()),
        }
    }

    /// Begin physical creation for the exact selected artifact. WebGPU keeps
    /// the established asynchronous override; native artifacts are immediate
    /// unless a profile-aware factory overrides this method.
    fn load_gpu_canvas_shader_artifact(
        &mut self,
        shader: &GpuCanvasShaderArtifact,
    ) -> GpuCanvasShaderLoad {
        match shader {
            GpuCanvasShaderArtifact::WebGpu(shader) => self.load_gpu_canvas_shader(shader),
            GpuCanvasShaderArtifact::WebGl2(_)
            | GpuCanvasShaderArtifact::TrustedAppleMetal(_)
            | GpuCanvasShaderArtifact::TrustedVulkanSpirV(_) => {
                GpuCanvasShaderLoad::Ready(self.make_gpu_canvas_shader_artifact(shader))
            }
        }
    }

    /// Publish one fresh lookup-owned occurrence from a module that this
    /// factory previously validated asynchronously. Browser WebGPU uses this
    /// to keep synchronous Lua lookup identity after `popErrorScope()` has
    /// completed; native factories do not need to override it.
    fn make_gpu_canvas_shader_occurrence(
        &mut self,
        _prepared: &Arc<dyn RenderGpuCanvasShader>,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        Err(GpuCanvasError::unsupported())
    }

    /// Execute one imported GPU-canvas plan and retain its result as a normal
    /// render image suitable for `Renderer::draw_image`.
    ///
    /// The default is intentionally fail-closed. Recording, callback, and
    /// other factories do not silently claim support merely because the
    /// scripting surface exists.
    fn make_gpu_canvas_image(
        &mut self,
        _vertex_shader: &Arc<dyn RenderGpuCanvasShader>,
        _fragment_shader: &Arc<dyn RenderGpuCanvasShader>,
        _plan: &GpuCanvasPlan,
    ) -> Result<Box<dyn RenderImage>, GpuCanvasError> {
        Err(GpuCanvasError::unsupported())
    }

    /// Execute a pipeline-indexed imported GPU-canvas submission.
    fn make_gpu_canvas_image_with_pipelines(
        &mut self,
        pipelines: &[GpuCanvasPipelineShaders],
        plan: &GpuCanvasPlan,
    ) -> Result<Box<dyn RenderImage>, GpuCanvasError> {
        let [pipeline] = pipelines else {
            return Err(GpuCanvasError::unsupported());
        };
        let fragment = pipeline.fragment.as_ref().unwrap_or(&pipeline.vertex);
        self.make_gpu_canvas_image(&pipeline.vertex, fragment, plan)
    }
}

// A type-erased proxy borrows the concrete factory for each operation, not for
// the surrounding script callback. That callback can enter an artboard which
// retains this same factory identity without manufacturing an aliasing &mut.
impl Factory for PersistentFactoryContext {
    fn supports_layer_mask(&self) -> bool {
        self.with_factory(|factory| factory.supports_layer_mask())
    }
    fn max_texture_size(&self) -> u32 {
        self.with_factory(|factory| factory.max_texture_size())
    }
    fn make_image_mesh_instances(&mut self, count: usize) -> ImageMeshInstancesHandle {
        self.with_factory(|factory| factory.make_image_mesh_instances(count))
    }
    fn persistent_context(&self) -> Option<PersistentFactoryContext> {
        Some(self.clone())
    }
    fn render_frame_id(&self) -> Option<u64> {
        self.try_with_factory(|factory| factory.render_frame_id())
            .flatten()
    }
    fn is_render_context(&self) -> bool {
        self.with_factory(|factory| factory.is_render_context())
    }
    fn ore(&mut self) -> Option<OreContextHandle> {
        self.with_factory(|factory| factory.ore())
    }
    fn render_context(&mut self) -> Option<PersistentFactoryContext> {
        if self.is_render_context() {
            Some(self.clone())
        } else {
            self.with_factory(|factory| factory.render_context())
        }
    }
    fn deferred_canvas_host(&mut self) -> Option<DeferredCanvasHostHandle> {
        self.with_factory(|factory| factory.deferred_canvas_host())
    }
    fn canvas_content_host(&mut self) -> Option<DeferredCanvasHostHandle> {
        self.with_factory(|factory| factory.canvas_content_host())
    }
    fn make_deferred_render_canvas(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
        self.with_factory(|factory| factory.make_deferred_render_canvas(width, height))
    }
    fn ensure_canvas_backing(&mut self, canvas: &RenderCanvasHandle) {
        self.with_factory(|factory| factory.ensure_canvas_backing(canvas));
    }
    fn make_render_buffer(
        &mut self,
        kind: RenderBufferType,
        flags: RenderBufferFlags,
        size: usize,
    ) -> Box<dyn RenderBuffer> {
        self.with_factory(|factory| factory.make_render_buffer(kind, flags, size))
    }
    fn make_linear_gradient(
        &mut self,
        sx: f32,
        sy: f32,
        ex: f32,
        ey: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        self.with_factory(|factory| factory.make_linear_gradient(sx, sy, ex, ey, colors, stops))
    }
    fn make_radial_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        self.with_factory(|factory| factory.make_radial_gradient(cx, cy, radius, colors, stops))
    }
    fn make_angular_gradient(
        &mut self,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        self.with_factory(|factory| factory.make_angular_gradient(colors, stops))
    }
    fn make_render_path(&mut self, path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
        self.with_factory(|factory| factory.make_render_path(path, fill_rule))
    }
    fn make_render_path_from_aabb(&mut self, bounds: Aabb) -> Box<dyn RenderPath> {
        self.with_factory(|factory| factory.make_render_path_from_aabb(bounds))
    }
    fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
        self.with_factory(|factory| factory.make_empty_render_path())
    }
    fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
        self.with_factory(|factory| factory.make_render_paint())
    }
    fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        self.with_factory(|factory| factory.decode_image(data))
    }
    fn supports_decoded_rgba8_upload(&self) -> bool {
        self.with_factory(|factory| factory.supports_decoded_rgba8_upload())
    }
    fn upload_decoded_rgba8_image(
        &mut self,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        self.with_factory(|factory| factory.upload_decoded_rgba8_image(width, height, pixels))
    }
    fn decode_font(&mut self, data: &[u8]) -> Result<DecodedFont, FontDecodeError> {
        self.with_factory(|factory| factory.decode_font(data))
    }
    fn decode_font_owned(&mut self, data: Vec<u8>) -> Result<DecodedFont, FontDecodeError> {
        self.with_factory(|factory| factory.decode_font_owned(data))
    }
    fn make_render_canvas(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
        self.with_factory(|factory| factory.make_render_canvas(width, height))
    }
    fn make_gpu_canvas_image_view(
        &mut self,
        image: Rc<dyn RenderImage>,
    ) -> Result<Rc<dyn RenderImage>, GpuCanvasError> {
        self.with_factory(|factory| factory.make_gpu_canvas_image_view(image))
    }
    fn gpu_canvas_shader_profile(&self) -> GpuCanvasShaderProfile {
        self.with_factory(|factory| factory.gpu_canvas_shader_profile())
    }
    fn make_gpu_canvas_shader(
        &mut self,
        shader: &GpuCanvasShader,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.with_factory(|factory| factory.make_gpu_canvas_shader(shader))
    }
    fn load_gpu_canvas_shader(&mut self, shader: &GpuCanvasShader) -> GpuCanvasShaderLoad {
        self.with_factory(|factory| factory.load_gpu_canvas_shader(shader))
    }
    fn make_gpu_canvas_shader_artifact(
        &mut self,
        shader: &GpuCanvasShaderArtifact,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.with_factory(|factory| factory.make_gpu_canvas_shader_artifact(shader))
    }
    fn load_gpu_canvas_shader_artifact(
        &mut self,
        shader: &GpuCanvasShaderArtifact,
    ) -> GpuCanvasShaderLoad {
        self.with_factory(|factory| factory.load_gpu_canvas_shader_artifact(shader))
    }
    fn make_gpu_canvas_shader_occurrence(
        &mut self,
        prepared: &Arc<dyn RenderGpuCanvasShader>,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.with_factory(|factory| factory.make_gpu_canvas_shader_occurrence(prepared))
    }
    fn make_gpu_canvas_image(
        &mut self,
        vertex: &Arc<dyn RenderGpuCanvasShader>,
        fragment: &Arc<dyn RenderGpuCanvasShader>,
        plan: &GpuCanvasPlan,
    ) -> Result<Box<dyn RenderImage>, GpuCanvasError> {
        self.with_factory(|factory| factory.make_gpu_canvas_image(vertex, fragment, plan))
    }
    fn make_gpu_canvas_image_with_pipelines(
        &mut self,
        pipelines: &[GpuCanvasPipelineShaders],
        plan: &GpuCanvasPlan,
    ) -> Result<Box<dyn RenderImage>, GpuCanvasError> {
        self.with_factory(|factory| factory.make_gpu_canvas_image_with_pipelines(pipelines, plan))
    }
}

impl<F: Factory + 'static> Factory for PersistentFactory<F> {
    fn supports_layer_mask(&self) -> bool {
        self.borrow().supports_layer_mask()
    }
    fn max_texture_size(&self) -> u32 {
        self.borrow().max_texture_size()
    }
    fn make_image_mesh_instances(&mut self, count: usize) -> ImageMeshInstancesHandle {
        self.borrow_mut().make_image_mesh_instances(count)
    }
    fn persistent_context(&self) -> Option<PersistentFactoryContext> {
        let identity = Rc::as_ptr(&self.access).cast::<()>();
        let access: Rc<dyn PersistentFactoryAccess> = self.access.clone();
        Some(PersistentFactoryContext { access, identity })
    }
    fn render_frame_id(&self) -> Option<u64> {
        self.try_borrow()
            .ok()
            .and_then(|factory| factory.render_frame_id())
    }

    fn is_render_context(&self) -> bool {
        self.borrow().is_render_context()
    }
    fn ore(&mut self) -> Option<OreContextHandle> {
        self.borrow_mut().ore()
    }
    fn render_context(&mut self) -> Option<PersistentFactoryContext> {
        if self.is_render_context() {
            self.persistent_context()
        } else {
            self.borrow_mut().render_context()
        }
    }
    fn deferred_canvas_host(&mut self) -> Option<DeferredCanvasHostHandle> {
        self.borrow_mut().deferred_canvas_host()
    }
    fn canvas_content_host(&mut self) -> Option<DeferredCanvasHostHandle> {
        self.borrow_mut().canvas_content_host()
    }
    fn make_deferred_render_canvas(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
        self.borrow_mut().make_deferred_render_canvas(width, height)
    }
    fn ensure_canvas_backing(&mut self, canvas: &RenderCanvasHandle) {
        self.borrow_mut().ensure_canvas_backing(canvas);
    }

    fn make_render_buffer(
        &mut self,
        buffer_type: RenderBufferType,
        flags: RenderBufferFlags,
        size_in_bytes: usize,
    ) -> Box<dyn RenderBuffer> {
        self.borrow_mut()
            .make_render_buffer(buffer_type, flags, size_in_bytes)
    }

    fn make_linear_gradient(
        &mut self,
        sx: f32,
        sy: f32,
        ex: f32,
        ey: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        self.borrow_mut()
            .make_linear_gradient(sx, sy, ex, ey, colors, stops)
    }

    fn make_radial_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        self.borrow_mut()
            .make_radial_gradient(cx, cy, radius, colors, stops)
    }

    fn make_angular_gradient(
        &mut self,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        self.borrow_mut().make_angular_gradient(colors, stops)
    }

    fn make_render_path(&mut self, raw_path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
        self.borrow_mut().make_render_path(raw_path, fill_rule)
    }

    fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
        self.borrow_mut().make_empty_render_path()
    }

    fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
        self.borrow_mut().make_render_paint()
    }

    fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        self.borrow_mut().decode_image(data)
    }

    fn supports_decoded_rgba8_upload(&self) -> bool {
        self.borrow().supports_decoded_rgba8_upload()
    }

    fn upload_decoded_rgba8_image(
        &mut self,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        self.borrow_mut()
            .upload_decoded_rgba8_image(width, height, pixels)
    }

    fn make_render_canvas(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
        self.borrow_mut().make_render_canvas(width, height)
    }

    fn make_gpu_canvas_image_view(
        &mut self,
        image: Rc<dyn RenderImage>,
    ) -> Result<Rc<dyn RenderImage>, GpuCanvasError> {
        self.borrow_mut().make_gpu_canvas_image_view(image)
    }

    fn gpu_canvas_shader_profile(&self) -> GpuCanvasShaderProfile {
        self.borrow().gpu_canvas_shader_profile()
    }

    fn make_gpu_canvas_shader(
        &mut self,
        shader: &GpuCanvasShader,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.borrow_mut().make_gpu_canvas_shader(shader)
    }

    fn load_gpu_canvas_shader(&mut self, shader: &GpuCanvasShader) -> GpuCanvasShaderLoad {
        self.borrow_mut().load_gpu_canvas_shader(shader)
    }

    fn make_gpu_canvas_shader_artifact(
        &mut self,
        shader: &GpuCanvasShaderArtifact,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.borrow_mut().make_gpu_canvas_shader_artifact(shader)
    }

    fn load_gpu_canvas_shader_artifact(
        &mut self,
        shader: &GpuCanvasShaderArtifact,
    ) -> GpuCanvasShaderLoad {
        self.borrow_mut().load_gpu_canvas_shader_artifact(shader)
    }

    fn make_gpu_canvas_shader_occurrence(
        &mut self,
        prepared: &Arc<dyn RenderGpuCanvasShader>,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.borrow_mut()
            .make_gpu_canvas_shader_occurrence(prepared)
    }

    fn make_gpu_canvas_image(
        &mut self,
        vertex_shader: &Arc<dyn RenderGpuCanvasShader>,
        fragment_shader: &Arc<dyn RenderGpuCanvasShader>,
        plan: &GpuCanvasPlan,
    ) -> Result<Box<dyn RenderImage>, GpuCanvasError> {
        self.borrow_mut()
            .make_gpu_canvas_image(vertex_shader, fragment_shader, plan)
    }

    fn make_gpu_canvas_image_with_pipelines(
        &mut self,
        pipelines: &[GpuCanvasPipelineShaders],
        plan: &GpuCanvasPlan,
    ) -> Result<Box<dyn RenderImage>, GpuCanvasError> {
        self.borrow_mut()
            .make_gpu_canvas_image_with_pipelines(pipelines, plan)
    }
}

#[derive(Debug, Default)]
struct RecordingStream {
    lines: String,
    semantic_commands: Vec<SemanticRecordingCommand>,
}

impl RecordingStream {
    fn line(&mut self, value: impl AsRef<str>) {
        self.lines.push_str(value.as_ref());
        self.lines.push('\n');
    }

    fn line_with(&mut self, write_line: impl FnOnce(&mut String)) {
        write_line(&mut self.lines);
        self.lines.push('\n');
    }

    fn semantic_line(&mut self, value: impl Into<String>) {
        let value = value.into();
        self.line(&value);
        self.semantic_commands
            .push(SemanticRecordingCommand::Line(value));
    }

    fn semantic(&mut self, command: SemanticRecordingCommand) {
        self.semantic_commands.push(command);
    }

    fn clear(&mut self) {
        self.lines.clear();
        self.semantic_commands.clear();
    }
}

#[derive(Debug, Clone)]
enum SemanticRecordingCommand {
    DrawImageMeshInstanced {
        image: Option<RecordingImageSnapshot>,
        sampler: ImageSampler,
        vertices: Option<RecordingBufferSnapshot>,
        uv_coords: Option<RecordingBufferSnapshot>,
        indices: Option<RecordingBufferSnapshot>,
        vertex_count: u32,
        index_count: u32,
        instances: Vec<ImageMeshInstanceData>,
    },
    Line(String),
    DrawPath {
        path: RecordingPathSnapshot,
        paint: RecordingPaintSnapshot,
    },
    ClipPath(RecordingPathSnapshot),
    DrawImage {
        image: Option<RecordingImageSnapshot>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
    },
    DrawImageMesh {
        image: Option<RecordingImageSnapshot>,
        sampler: ImageSampler,
        vertices: Option<RecordingBufferSnapshot>,
        uv_coords: Option<RecordingBufferSnapshot>,
        indices: Option<RecordingBufferSnapshot>,
        vertex_count: u32,
        index_count: u32,
        blend_mode: BlendMode,
        opacity: f32,
    },
}

#[derive(Debug, Clone)]
struct RecordingPathSnapshot {
    id: u64,
    raw_path: RawPath,
    fill_rule: FillRule,
}

#[derive(Debug, Clone)]
struct RecordingPaintSnapshot {
    id: u64,
    style: RenderPaintStyle,
    color: ColorInt,
    thickness: f32,
    join: StrokeJoin,
    cap: StrokeCap,
    feather: f32,
    blend_mode: BlendMode,
    shader: Option<RecordingShaderSnapshot>,
    shader_transform: Mat2D,
}

#[derive(Debug, Clone)]
struct RecordingShaderSnapshot {
    id: u64,
    gradient: RecordingGradientSnapshot,
}

#[derive(Debug, Clone)]
enum RecordingGradientSnapshot {
    Linear {
        sx: f32,
        sy: f32,
        ex: f32,
        ey: f32,
        colors: Vec<ColorInt>,
        stops: Vec<f32>,
    },
    Radial {
        cx: f32,
        cy: f32,
        radius: f32,
        colors: Vec<ColorInt>,
        stops: Vec<f32>,
    },
}

#[derive(Debug, Clone)]
struct RecordingImageSnapshot {
    id: u64,
    width: u32,
    height: u32,
    data: Vec<u8>,
}

#[derive(Debug, Clone)]
struct RecordingBufferSnapshot {
    id: u64,
    buffer_type: RenderBufferType,
    flags: RenderBufferFlags,
    bytes: Vec<u8>,
}

pub struct RecordingRenderer {
    stream: Rc<RefCell<RecordingStream>>,
}

impl RecordingRenderer {
    fn new(stream: Rc<RefCell<RecordingStream>>) -> Self {
        Self { stream }
    }
}

pub struct RecordingFactory {
    stream: Rc<RefCell<RecordingStream>>,
    next_image_id: u64,
    next_paint_id: u64,
    next_path_id: u64,
    next_buffer_id: u64,
    next_shader_id: u64,
}

/// An allocator- and render-cache-independent semantic recording.
///
/// Resource identities are alpha-renamed independently for paths, paints,
/// shaders, images, and buffers. References retain their relationships while
/// incidental allocator numbers disappear from comparisons and fingerprints.
/// Draw commands snapshot complete retained resource state, so the result does
/// not depend on whether the raw golden stream included resource creation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalRecording {
    stream: String,
    fnv1a64: u64,
}

impl CanonicalRecording {
    pub fn stream(&self) -> &str {
        &self.stream
    }

    pub fn fnv1a64(&self) -> u64 {
        self.fnv1a64
    }

    pub fn fnv1a64_hex(&self) -> String {
        format!("{:016x}", self.fnv1a64)
    }
}

pub struct NullRenderer;

impl NullRenderer {
    pub fn new() -> Self {
        Self
    }
}

impl Default for NullRenderer {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Default)]
pub struct NullFactory;

impl NullFactory {
    pub fn new() -> Self {
        Self
    }

    pub fn make_renderer(&self) -> NullRenderer {
        NullRenderer::new()
    }
}

impl RecordingFactory {
    pub fn new() -> Self {
        let stream = Rc::new(RefCell::new(RecordingStream::default()));
        stream.borrow_mut().line("rive-golden-stream-v1");
        Self {
            stream,
            next_image_id: 1,
            next_paint_id: 1,
            next_path_id: 1,
            next_buffer_id: 1,
            next_shader_id: 1,
        }
    }

    pub fn make_renderer(&self) -> RecordingRenderer {
        RecordingRenderer::new(Rc::clone(&self.stream))
    }

    pub fn source(&mut self, file: &str, artboard: &str, scene: &str) {
        self.stream.borrow_mut().semantic_line(format!(
            "source file={} artboard={} scene={}",
            quoted_string(file),
            quoted_string(artboard),
            quoted_string(scene)
        ));
    }

    pub fn add_sample(&mut self, seconds: f32) {
        self.stream
            .borrow_mut()
            .semantic_line(format!("sample seconds={}", float_to_string(seconds)));
    }

    pub fn add_input_event(&mut self, kind: &str, seconds: f32, x: f32, y: f32, pointer_id: i32) {
        self.stream.borrow_mut().semantic_line(format!(
            "input kind={kind} seconds={} position=({},{}) pointerId={pointer_id}",
            float_to_string(seconds),
            float_to_string(x),
            float_to_string(y)
        ));
    }

    pub fn add_set_input_boolean(&mut self, seconds: f32, name: &str, value: bool) {
        self.stream.borrow_mut().semantic_line(format!(
            "setInput seconds={} name={} type=bool value={value}",
            float_to_string(seconds),
            quoted_string(name)
        ));
    }

    pub fn add_set_input_number(&mut self, seconds: f32, name: &str, value: f32) {
        self.stream.borrow_mut().semantic_line(format!(
            "setInput seconds={} name={} type=number value={}",
            float_to_string(seconds),
            quoted_string(name),
            float_to_string(value)
        ));
    }

    pub fn add_set_input_trigger(&mut self, seconds: f32, name: &str) {
        self.stream.borrow_mut().semantic_line(format!(
            "setInput seconds={} name={} type=trigger",
            float_to_string(seconds),
            quoted_string(name)
        ));
    }

    pub fn add_view_model_boolean(&mut self, seconds: f32, property: &str, value: bool) {
        self.stream.borrow_mut().semantic_line(format!(
            "viewModel seconds={} path={} type=bool value={value}",
            float_to_string(seconds),
            quoted_string(property)
        ));
    }

    pub fn add_view_model_number(&mut self, seconds: f32, property: &str, value: f32) {
        self.stream.borrow_mut().semantic_line(format!(
            "viewModel seconds={} path={} type=number value={}",
            float_to_string(seconds),
            quoted_string(property),
            float_to_string(value)
        ));
    }

    pub fn add_view_model_string(&mut self, seconds: f32, property: &str, value: &str) {
        self.stream.borrow_mut().semantic_line(format!(
            "viewModel seconds={} path={} type=string value={}",
            float_to_string(seconds),
            quoted_string(property),
            quoted_string(value)
        ));
    }

    pub fn add_view_model_enum(&mut self, seconds: f32, property: &str, value: u32) {
        self.stream.borrow_mut().semantic_line(format!(
            "viewModel seconds={} path={} type=enum value={value}",
            float_to_string(seconds),
            quoted_string(property)
        ));
    }

    pub fn add_view_model_color(&mut self, seconds: f32, property: &str, value: u32) {
        self.stream.borrow_mut().semantic_line(format!(
            "viewModel seconds={} path={} type=color value=0x{value:08x}",
            float_to_string(seconds),
            quoted_string(property)
        ));
    }

    pub fn add_view_model_trigger(&mut self, seconds: f32, property: &str) {
        self.stream.borrow_mut().semantic_line(format!(
            "viewModel seconds={} path={} type=trigger",
            float_to_string(seconds),
            quoted_string(property)
        ));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_resize(
        &mut self,
        seconds: f32,
        width: f32,
        height: f32,
        dpr: f32,
        pixel_width: u32,
        pixel_height: u32,
    ) {
        self.stream.borrow_mut().semantic_line(format!(
            "resize seconds={} logical=({},{}) dpr={} pixels=({pixel_width},{pixel_height})",
            float_to_string(seconds),
            float_to_string(width),
            float_to_string(height),
            float_to_string(dpr)
        ));
    }

    // Event/state side-channel lines (docs/side-channel-format.md). Formats
    // must stay byte-compatible with the C++ runner's RecordingFactory
    // emitters in tools/golden-runner/recording_renderer.cpp.

    pub fn add_advance(&mut self, seconds: f32, settled: bool) {
        self.stream.borrow_mut().semantic_line(format!(
            "advance seconds={} settled={settled}",
            float_to_string(seconds)
        ));
    }

    pub fn add_advance_with_states(&mut self, seconds: f32, settled: bool, states_changed: usize) {
        self.stream.borrow_mut().semantic_line(format!(
            "advance seconds={} settled={settled} statesChanged={states_changed}",
            float_to_string(seconds)
        ));
    }

    pub fn add_side_channel_event(&mut self, event: &SideChannelEvent) {
        let mut line = format!(
            "event type={} name={} delay={}",
            event.core_type,
            quoted_string(&event.name),
            float_to_string(event.delay)
        );
        if let Some((url, target)) = &event.url_target {
            line.push_str(&format!(" url={} target={target}", quoted_string(url)));
        }
        line.push_str(" props=[");
        for (index, property) in event.properties.iter().enumerate() {
            if index != 0 {
                line.push(',');
            }
            line.push_str(&format!("{{name={},value=", quoted_string(&property.name)));
            match &property.value {
                SideChannelEventPropertyValue::Number(value) => {
                    line.push_str(&float_to_string(*value));
                }
                SideChannelEventPropertyValue::Bool(value) => {
                    line.push_str(if *value { "true" } else { "false" });
                }
                SideChannelEventPropertyValue::String(value) => {
                    line.push_str(&quoted_string(value));
                }
                SideChannelEventPropertyValue::Color(value) => {
                    line.push_str(&format!("0x{value:08x}"));
                }
                SideChannelEventPropertyValue::Uint(value) => {
                    line.push_str(&value.to_string());
                }
            }
            line.push('}');
        }
        line.push(']');
        self.stream.borrow_mut().semantic_line(line);
    }

    pub fn add_semantics_diff(&mut self, diff: &SideChannelSemanticsDiff) {
        self.stream.borrow_mut().semantic_line(format!(
            "semantics frame={} treeVersion={} rootId={}",
            diff.frame_number, diff.tree_version, diff.root_id
        ));

        let mut removed = String::from("semantics removed ids=[");
        write_u32_list(&mut removed, &diff.removed);
        removed.push(']');
        self.stream.borrow_mut().semantic_line(removed);

        self.stream
            .borrow_mut()
            .semantic_line(semantics_nodes_line("added", &diff.added));
        self.stream
            .borrow_mut()
            .semantic_line(semantics_nodes_line("moved", &diff.moved));

        let mut children = String::from("semantics childrenUpdated entries=[");
        for (index, update) in diff.children_updated.iter().enumerate() {
            if index != 0 {
                children.push(',');
            }
            write!(children, "{{parentId={},childIds=[", update.parent_id)
                .expect("writing to a String cannot fail");
            write_u32_list(&mut children, &update.child_ids);
            children.push_str("]}");
        }
        children.push(']');
        self.stream.borrow_mut().semantic_line(children);

        self.stream.borrow_mut().semantic_line(semantics_nodes_line(
            "updatedSemantic",
            &diff.updated_semantic,
        ));

        let mut geometry = String::from("semantics updatedGeometry bounds=[");
        for (index, update) in diff.updated_geometry.iter().enumerate() {
            if index != 0 {
                geometry.push(',');
            }
            write!(geometry, "{{id={},bounds=(", update.id)
                .expect("writing to a String cannot fail");
            write_semantics_bounds(
                &mut geometry,
                update.min_x,
                update.min_y,
                update.max_x,
                update.max_y,
            );
            geometry.push_str(")}");
        }
        geometry.push(']');
        self.stream.borrow_mut().semantic_line(geometry);
    }

    pub fn add_semantic_action(
        &mut self,
        seconds: f32,
        node_id: u32,
        action: &str,
        dispatched: bool,
    ) {
        let outcome = if dispatched { "dispatched" } else { "missing" };
        self.stream.borrow_mut().semantic_line(format!(
            "semanticAction seconds={} nodeId={node_id} action={action} outcome={outcome}",
            float_to_string(seconds)
        ));
    }

    pub fn add_semantic_focus(&mut self, seconds: f32, node_id: u32, focused: bool) {
        let outcome = if focused { "focused" } else { "rejected" };
        self.stream.borrow_mut().semantic_line(format!(
            "semanticFocus seconds={} nodeId={node_id} outcome={outcome}",
            float_to_string(seconds)
        ));
    }

    pub fn add_hit_result(&mut self, result: &str) {
        self.stream
            .borrow_mut()
            .semantic_line(format!("hit result={result}"));
    }

    pub fn add_frame(&mut self) {
        self.stream.borrow_mut().semantic_line("frame");
    }

    pub fn frame_size(&mut self, width: u32, height: u32) {
        self.stream
            .borrow_mut()
            .semantic_line(format!("frameSize width={width} height={height}"));
    }

    pub fn clear_color(&mut self, color: ColorInt) {
        self.stream
            .borrow_mut()
            .semantic_line(format!("clearColor value=0x{color:08x}"));
    }

    pub fn stream(&self) -> String {
        self.stream.borrow().lines.clone()
    }

    pub fn canonical_recording(&self) -> CanonicalRecording {
        let stream = canonicalize_recording_commands(&self.stream.borrow().semantic_commands);
        let fnv1a64 = fnv1a64(stream.as_bytes());
        CanonicalRecording { stream, fnv1a64 }
    }

    pub fn clear(&mut self) {
        let mut stream = self.stream.borrow_mut();
        stream.clear();
        stream.line("rive-golden-stream-v1");
    }
}

impl Default for RecordingFactory {
    fn default() -> Self {
        Self::new()
    }
}

impl Factory for RecordingFactory {
    fn make_render_buffer(
        &mut self,
        buffer_type: RenderBufferType,
        flags: RenderBufferFlags,
        size_in_bytes: usize,
    ) -> Box<dyn RenderBuffer> {
        let id = self.next_buffer_id;
        self.next_buffer_id += 1;
        self.stream.borrow_mut().line(format!(
            "makeRenderBuffer id={id} type={} flags={} size={size_in_bytes}",
            buffer_type as u8, flags as u8
        ));
        Box::new(RecordingRenderBuffer {
            stream: Rc::clone(&self.stream),
            id,
            buffer_type,
            flags,
            bytes: vec![0; size_in_bytes],
        })
    }

    fn make_linear_gradient(
        &mut self,
        sx: f32,
        sy: f32,
        ex: f32,
        ey: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        assert_eq!(colors.len(), stops.len());
        let id = self.next_shader_id;
        self.next_shader_id += 1;
        let mut line = format!(
            "makeLinearGradient id={id} start=({},{}) end=({},{}) stops=[",
            float_to_string(sx),
            float_to_string(sy),
            float_to_string(ex),
            float_to_string(ey)
        );
        write_stops(&mut line, colors, stops);
        line.push(']');
        self.stream.borrow_mut().line(line);
        Box::new(RecordingRenderShader {
            identity: Rc::new(()),
            id,
            gradient: RecordingGradientSnapshot::Linear {
                sx,
                sy,
                ex,
                ey,
                colors: colors.to_vec(),
                stops: stops.to_vec(),
            },
        })
    }

    fn make_radial_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        assert_eq!(colors.len(), stops.len());
        let id = self.next_shader_id;
        self.next_shader_id += 1;
        let mut line = format!(
            "makeRadialGradient id={id} center=({},{}) radius={} stops=[",
            float_to_string(cx),
            float_to_string(cy),
            float_to_string(radius)
        );
        write_stops(&mut line, colors, stops);
        line.push(']');
        self.stream.borrow_mut().line(line);
        Box::new(RecordingRenderShader {
            identity: Rc::new(()),
            id,
            gradient: RecordingGradientSnapshot::Radial {
                cx,
                cy,
                radius,
                colors: colors.to_vec(),
                stops: stops.to_vec(),
            },
        })
    }

    fn make_render_path(&mut self, raw_path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
        let id = self.next_path_id;
        self.next_path_id += 1;
        let path = RecordingRenderPath {
            id,
            raw_path,
            fill_rule,
        };
        self.stream.borrow_mut().line_with(|line| {
            line.push_str("makeRenderPath ");
            path.write_snapshot(line);
        });
        Box::new(path)
    }

    fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
        let id = self.next_path_id;
        self.next_path_id += 1;
        let path = RecordingRenderPath {
            id,
            raw_path: RawPath::new(),
            fill_rule: FillRule::NonZero,
        };
        self.stream.borrow_mut().line_with(|line| {
            line.push_str("makeEmptyRenderPath ");
            path.write_snapshot(line);
        });
        Box::new(path)
    }

    fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
        let id = self.next_paint_id;
        self.next_paint_id += 1;
        let paint = RecordingRenderPaint {
            id,
            style: RenderPaintStyle::Fill,
            color: 0xff000000,
            thickness: 1.0,
            join: StrokeJoin::Miter,
            cap: StrokeCap::Butt,
            feather: 0.0,
            blend_mode: BlendMode::SrcOver,
            shader: None,
            shader_transform: Mat2D::IDENTITY,
        };
        self.stream.borrow_mut().line_with(|line| {
            line.push_str("makeRenderPaint ");
            paint.write_snapshot(line);
        });
        Box::new(paint)
    }

    fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        let id = self.next_image_id;
        self.next_image_id += 1;
        let (width, height) = encoded_image_dimensions(data);
        self.stream.borrow_mut().line(format!(
            "decodeImage id={id} width={width} height={height} data={}",
            hex_bytes(data)
        ));
        Ok(Box::new(RecordingRenderImage {
            size_state: Default::default(),
            id,
            width,
            height,
            data: Rc::from(data),
            identity: Rc::new(()),
        }))
    }
}

impl Factory for NullFactory {
    fn make_render_buffer(
        &mut self,
        buffer_type: RenderBufferType,
        flags: RenderBufferFlags,
        size_in_bytes: usize,
    ) -> Box<dyn RenderBuffer> {
        Box::new(NullRenderBuffer {
            buffer_type,
            flags,
            bytes: vec![0; size_in_bytes],
        })
    }

    fn make_linear_gradient(
        &mut self,
        _sx: f32,
        _sy: f32,
        _ex: f32,
        _ey: f32,
        _colors: &[ColorInt],
        _stops: &[f32],
    ) -> Box<dyn RenderShader> {
        Box::new(NullRenderShader(Rc::new(())))
    }

    fn make_radial_gradient(
        &mut self,
        _cx: f32,
        _cy: f32,
        _radius: f32,
        _colors: &[ColorInt],
        _stops: &[f32],
    ) -> Box<dyn RenderShader> {
        Box::new(NullRenderShader(Rc::new(())))
    }

    fn make_render_path(&mut self, raw_path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
        Box::new(NullRenderPath {
            raw_path,
            fill_rule,
        })
    }

    fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
        Box::new(NullRenderPath {
            raw_path: RawPath::new(),
            fill_rule: FillRule::NonZero,
        })
    }

    fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
        Box::new(NullRenderPaint {
            style: RenderPaintStyle::Fill,
            color: 0xff000000,
            thickness: 1.0,
            join: StrokeJoin::Miter,
            cap: StrokeCap::Butt,
            feather: 0.0,
            blend_mode: BlendMode::SrcOver,
        })
    }

    fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        let (width, height) = encoded_image_dimensions(data);
        Ok(Box::new(NullRenderImage {
            size_state: Default::default(),
            width,
            height,
            identity: Rc::new(()),
        }))
    }
}

#[derive(Clone)]
struct NullRenderShader(Rc<()>);

impl RenderShader for NullRenderShader {
    fn retain_shader(&self) -> Rc<dyn RenderShader> {
        Rc::new(self.clone())
    }
    fn shader_identity(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone)]
struct NullRenderImage {
    size_state: crate::RenderImageSizeState,
    identity: Rc<()>,
    width: u32,
    height: u32,
}

impl RenderImage for NullRenderImage {
    fn image_size_state(&self) -> &crate::RenderImageSizeState {
        &self.size_state
    }
    fn retain_image(&self) -> Rc<dyn RenderImage> {
        Rc::new(self.clone())
    }
    fn image_identity(&self) -> usize {
        Rc::as_ptr(&self.identity) as usize
    }
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn width(&self) -> u32 {
        self.size_state.visible_width(self.width)
    }

    fn height(&self) -> u32 {
        self.size_state.visible_height(self.height)
    }
}

struct NullRenderPaint {
    style: RenderPaintStyle,
    color: ColorInt,
    thickness: f32,
    join: StrokeJoin,
    cap: StrokeCap,
    feather: f32,
    blend_mode: BlendMode,
}

impl RenderPaint for NullRenderPaint {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn style(&mut self, style: RenderPaintStyle) {
        self.style = style;
    }

    fn color(&mut self, value: ColorInt) {
        self.color = value;
    }

    fn thickness(&mut self, value: f32) {
        self.thickness = value;
    }

    fn join(&mut self, value: StrokeJoin) {
        self.join = value;
    }

    fn cap(&mut self, value: StrokeCap) {
        self.cap = value;
    }

    fn feather(&mut self, value: f32) {
        self.feather = value;
    }

    fn blend_mode(&mut self, value: BlendMode) {
        self.blend_mode = value;
    }

    fn shader(&mut self, _shader: Option<&dyn RenderShader>) {}
    fn shader_transform(&mut self, _transform: Mat2D) {}

    fn invalidate_stroke(&mut self) {}

    fn modulated_image(
        &mut self,
        _image: Option<&dyn RenderImage>,
        _sampler: ImageSampler,
        _transform: Mat2D,
    ) {
    }
}

struct NullRenderPath {
    raw_path: RawPath,
    fill_rule: FillRule,
}

impl RenderPath for NullRenderPath {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn rewind(&mut self) {
        self.raw_path.rewind();
    }

    fn reserve(&mut self, verbs: usize, points: usize) {
        self.raw_path.reserve(verbs, points);
    }

    fn fill_rule(&mut self, value: FillRule) {
        self.fill_rule = value;
    }

    fn add_render_path(&mut self, path: &dyn RenderPath, transform: Mat2D) {
        let path = null_path(path);
        self.raw_path.add_path(&path.raw_path, transform);
    }

    fn add_render_path_self(&mut self, transform: Mat2D) {
        let source = self.raw_path.clone();
        self.raw_path.add_path(&source, transform);
    }

    fn add_render_path_backwards(&mut self, path: &dyn RenderPath, transform: Mat2D) {
        let path = null_path(path);
        self.raw_path
            .add_path_backwards_with_transform(&path.raw_path, transform);
    }

    fn add_raw_path(&mut self, path: RawPathRef<'_>) {
        self.raw_path.add_path_view(path);
    }

    fn move_to(&mut self, x: f32, y: f32) {
        self.raw_path.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.raw_path.line_to(x, y);
    }

    fn cubic_to(&mut self, ox: f32, oy: f32, ix: f32, iy: f32, x: f32, y: f32) {
        self.raw_path.cubic_to(ox, oy, ix, iy, x, y);
    }

    fn close(&mut self) {
        self.raw_path.close();
    }
}

struct NullRenderBuffer {
    buffer_type: RenderBufferType,
    flags: RenderBufferFlags,
    bytes: Vec<u8>,
}

impl RenderBuffer for NullRenderBuffer {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn buffer_type(&self) -> RenderBufferType {
        self.buffer_type
    }

    fn flags(&self) -> RenderBufferFlags {
        self.flags
    }

    fn size_in_bytes(&self) -> usize {
        self.bytes.len()
    }

    fn map_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }

    fn unmap(&mut self) {}
}

impl Renderer for NullRenderer {
    fn draw_image_mesh_instanced(
        &mut self,
        _: Option<&dyn RenderImage>,
        _: ImageSampler,
        _: Option<&dyn RenderBuffer>,
        _: Option<&dyn RenderBuffer>,
        _: Option<&dyn RenderBuffer>,
        _: u32,
        _: u32,
        _: Option<&ImageMeshInstancesHandle>,
    ) {
    }
    fn save(&mut self) {}

    fn restore(&mut self) {}

    fn transform(&mut self, _transform: Mat2D) {}

    fn draw_path(&mut self, _path: &dyn RenderPath, _paint: &dyn RenderPaint) {}

    fn clip_path(&mut self, _path: &dyn RenderPath) {}

    fn draw_image(
        &mut self,
        _image: Option<&dyn RenderImage>,
        _sampler: ImageSampler,
        _blend_mode: BlendMode,
        _opacity: f32,
    ) {
    }

    fn draw_image_mesh(
        &mut self,
        _image: Option<&dyn RenderImage>,
        _sampler: ImageSampler,
        _vertices: Option<&dyn RenderBuffer>,
        _uv_coords: Option<&dyn RenderBuffer>,
        _indices: Option<&dyn RenderBuffer>,
        _vertex_count: u32,
        _index_count: u32,
        _blend_mode: BlendMode,
        _opacity: f32,
    ) {
    }

    fn modulate_opacity(&mut self, _opacity: f32) {}
}

fn null_path(path: &dyn RenderPath) -> &NullRenderPath {
    path.as_any()
        .downcast_ref::<NullRenderPath>()
        .expect("NullFactory requires NullRenderPath")
}

#[derive(Clone)]
struct RecordingRenderShader {
    identity: Rc<()>,
    id: u64,
    gradient: RecordingGradientSnapshot,
}

impl RecordingRenderShader {
    fn snapshot(&self) -> RecordingShaderSnapshot {
        RecordingShaderSnapshot {
            id: self.id,
            gradient: self.gradient.clone(),
        }
    }
}

impl RenderShader for RecordingRenderShader {
    fn retain_shader(&self) -> Rc<dyn RenderShader> {
        Rc::new(self.clone())
    }
    fn shader_identity(&self) -> usize {
        Rc::as_ptr(&self.identity) as usize
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone)]
struct RecordingRenderImage {
    size_state: crate::RenderImageSizeState,
    id: u64,
    width: u32,
    height: u32,
    data: Rc<[u8]>,
    identity: Rc<()>,
}

impl RecordingRenderImage {
    fn snapshot(&self) -> RecordingImageSnapshot {
        RecordingImageSnapshot {
            id: self.id,
            width: self.width(),
            height: self.height(),
            data: self.data.to_vec(),
        }
    }
}

impl RenderImage for RecordingRenderImage {
    fn image_size_state(&self) -> &crate::RenderImageSizeState {
        &self.size_state
    }
    fn retain_image(&self) -> Rc<dyn RenderImage> {
        Rc::new(self.clone())
    }
    fn image_identity(&self) -> usize {
        Rc::as_ptr(&self.identity) as usize
    }
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn width(&self) -> u32 {
        self.size_state.visible_width(self.width)
    }

    fn height(&self) -> u32 {
        self.size_state.visible_height(self.height)
    }
}

struct RecordingRenderPaint {
    id: u64,
    style: RenderPaintStyle,
    color: ColorInt,
    thickness: f32,
    join: StrokeJoin,
    cap: StrokeCap,
    feather: f32,
    blend_mode: BlendMode,
    shader: Option<RecordingShaderSnapshot>,
    shader_transform: Mat2D,
}

impl RecordingRenderPaint {
    fn snapshot(&self) -> RecordingPaintSnapshot {
        RecordingPaintSnapshot {
            id: self.id,
            style: self.style,
            color: self.color,
            thickness: self.thickness,
            join: self.join,
            cap: self.cap,
            feather: self.feather,
            blend_mode: self.blend_mode,
            shader: self.shader.clone(),
            shader_transform: self.shader_transform,
        }
    }

    fn write_snapshot(&self, out: &mut String) {
        write!(out, "{{id={},style=", self.id).expect("writing to a String cannot fail");
        out.push_str(match self.style {
            RenderPaintStyle::Stroke => "stroke",
            RenderPaintStyle::Fill => "fill",
        });
        out.push_str(",color=");
        write_color(out, self.color);
        out.push_str(",thickness=");
        write_float(out, self.thickness);
        write!(
            out,
            ",join={},cap={},feather=",
            self.join as u32, self.cap as u32
        )
        .expect("writing to a String cannot fail");
        write_float(out, self.feather);
        write!(
            out,
            ",blendMode={},shader={}",
            self.blend_mode as u8,
            self.shader.as_ref().map_or(0, |shader| shader.id)
        )
        .expect("writing to a String cannot fail");
        write_paint_shader_transform(out, self.shader_transform);
        out.push('}');
    }
}

impl RenderPaint for RecordingRenderPaint {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn style(&mut self, style: RenderPaintStyle) {
        self.style = style;
    }

    fn color(&mut self, value: ColorInt) {
        self.color = value;
    }

    fn thickness(&mut self, value: f32) {
        self.thickness = value;
    }

    fn join(&mut self, value: StrokeJoin) {
        self.join = value;
    }

    fn cap(&mut self, value: StrokeCap) {
        self.cap = value;
    }

    fn feather(&mut self, value: f32) {
        self.feather = value;
    }

    fn blend_mode(&mut self, value: BlendMode) {
        self.blend_mode = value;
    }

    fn shader(&mut self, shader: Option<&dyn RenderShader>) {
        self.shader = shader
            .and_then(|shader| shader.as_any().downcast_ref::<RecordingRenderShader>())
            .map(RecordingRenderShader::snapshot);
    }

    fn shader_transform(&mut self, transform: Mat2D) {
        self.shader_transform = transform;
    }

    fn invalidate_stroke(&mut self) {}
}

struct RecordingRenderPath {
    id: u64,
    raw_path: RawPath,
    fill_rule: FillRule,
}

impl RecordingRenderPath {
    fn snapshot(&self) -> RecordingPathSnapshot {
        RecordingPathSnapshot {
            id: self.id,
            raw_path: self.raw_path.clone(),
            fill_rule: self.fill_rule,
        }
    }

    fn write_snapshot(&self, out: &mut String) {
        write!(
            out,
            "{{id={},fillRule={},path=",
            self.id, self.fill_rule as u8
        )
        .expect("writing to a String cannot fail");
        write_raw_path(out, &self.raw_path);
        out.push('}');
    }
}

impl RenderPath for RecordingRenderPath {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn rewind(&mut self) {
        self.raw_path.rewind();
    }

    fn reserve(&mut self, verbs: usize, points: usize) {
        self.raw_path.reserve(verbs, points);
    }

    fn fill_rule(&mut self, value: FillRule) {
        self.fill_rule = value;
    }

    fn add_render_path(&mut self, path: &dyn RenderPath, transform: Mat2D) {
        let path = recording_path(path);
        self.raw_path.add_path(&path.raw_path, transform);
    }

    fn add_render_path_self(&mut self, transform: Mat2D) {
        let source = self.raw_path.clone();
        self.raw_path.add_path(&source, transform);
    }

    fn add_render_path_backwards(&mut self, path: &dyn RenderPath, transform: Mat2D) {
        let path = recording_path(path);
        self.raw_path
            .add_path_backwards_with_transform(&path.raw_path, transform);
    }

    fn add_raw_path(&mut self, path: RawPathRef<'_>) {
        self.raw_path.add_path_view(path);
    }

    fn move_to(&mut self, x: f32, y: f32) {
        self.raw_path.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.raw_path.line_to(x, y);
    }

    fn cubic_to(&mut self, ox: f32, oy: f32, ix: f32, iy: f32, x: f32, y: f32) {
        self.raw_path.cubic_to(ox, oy, ix, iy, x, y);
    }

    fn close(&mut self) {
        self.raw_path.close();
    }
}

struct RecordingRenderBuffer {
    stream: Rc<RefCell<RecordingStream>>,
    id: u64,
    buffer_type: RenderBufferType,
    flags: RenderBufferFlags,
    bytes: Vec<u8>,
}

impl RecordingRenderBuffer {
    fn snapshot(&self) -> RecordingBufferSnapshot {
        RecordingBufferSnapshot {
            id: self.id,
            buffer_type: self.buffer_type,
            flags: self.flags,
            bytes: self.bytes.clone(),
        }
    }
}

impl RenderBuffer for RecordingRenderBuffer {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn buffer_type(&self) -> RenderBufferType {
        self.buffer_type
    }

    fn flags(&self) -> RenderBufferFlags {
        self.flags
    }

    fn size_in_bytes(&self) -> usize {
        self.bytes.len()
    }

    fn map_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }

    fn unmap(&mut self) {
        self.stream.borrow_mut().line(format!(
            "bufferData id={} type={} size={} data={}",
            self.id,
            self.buffer_type as u8,
            self.bytes.len(),
            hex_bytes(&self.bytes)
        ));
    }
}

impl Renderer for RecordingRenderer {
    fn draw_image_mesh_instanced(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uv_coords: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        instances: Option<&ImageMeshInstancesHandle>,
    ) {
        let instances = instances
            .map(|value| value.borrow().instance_data().to_vec())
            .unwrap_or_default();
        let mut stream = self.stream.borrow_mut();
        stream.line(format!(
            "drawImageMeshInstanced image={} sampler={} vertices={} uvs={} indices={} vertexCount={} indexCount={} instances={}",
            image_id(image), sampler_to_string(sampler), buffer_id(vertices),
            buffer_id(uv_coords), buffer_id(indices), vertex_count, index_count,
            mesh_instances_to_string(&instances),
        ));
        stream.semantic(SemanticRecordingCommand::DrawImageMeshInstanced {
            image: image_snapshot(image),
            sampler,
            vertices: buffer_snapshot(vertices),
            uv_coords: buffer_snapshot(uv_coords),
            indices: buffer_snapshot(indices),
            vertex_count,
            index_count,
            instances,
        });
    }
    fn save(&mut self) {
        self.stream.borrow_mut().semantic_line("save");
    }

    fn restore(&mut self) {
        self.stream.borrow_mut().semantic_line("restore");
    }

    fn transform(&mut self, transform: Mat2D) {
        self.stream
            .borrow_mut()
            .semantic_line(format!("transform matrix={}", mat_to_string(transform)));
    }

    fn draw_path(&mut self, path: &dyn RenderPath, paint: &dyn RenderPaint) {
        let path = recording_path(path);
        let paint = recording_paint(paint);
        let mut stream = self.stream.borrow_mut();
        stream.line_with(|line| {
            line.push_str("drawPath path=");
            path.write_snapshot(line);
            line.push_str(" paint=");
            paint.write_snapshot(line);
        });
        stream.semantic(SemanticRecordingCommand::DrawPath {
            path: path.snapshot(),
            paint: paint.snapshot(),
        });
    }

    fn clip_path(&mut self, path: &dyn RenderPath) {
        let path = recording_path(path);
        let mut stream = self.stream.borrow_mut();
        stream.line_with(|line| {
            line.push_str("clipPath path=");
            path.write_snapshot(line);
        });
        stream.semantic(SemanticRecordingCommand::ClipPath(path.snapshot()));
    }

    fn draw_image(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
    ) {
        let mut stream = self.stream.borrow_mut();
        stream.line(format!(
            "drawImage image={} sampler={} blendMode={} opacity={}",
            image_id(image),
            sampler_to_string(sampler),
            blend_mode as u8,
            float_to_string(opacity)
        ));
        stream.semantic(SemanticRecordingCommand::DrawImage {
            image: image_snapshot(image),
            sampler,
            blend_mode,
            opacity,
        });
    }

    fn draw_image_mesh(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uv_coords: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend_mode: BlendMode,
        opacity: f32,
    ) {
        let mut stream = self.stream.borrow_mut();
        stream.line(format!(
            "drawImageMesh image={} sampler={} vertices={} uvs={} indices={} vertexCount={} indexCount={} blendMode={} opacity={}",
            image_id(image),
            sampler_to_string(sampler),
            buffer_id(vertices),
            buffer_id(uv_coords),
            buffer_id(indices),
            vertex_count,
            index_count,
            blend_mode as u8,
            float_to_string(opacity)
        ));
        stream.semantic(SemanticRecordingCommand::DrawImageMesh {
            image: image_snapshot(image),
            sampler,
            vertices: buffer_snapshot(vertices),
            uv_coords: buffer_snapshot(uv_coords),
            indices: buffer_snapshot(indices),
            vertex_count,
            index_count,
            blend_mode,
            opacity,
        });
    }

    fn modulate_opacity(&mut self, opacity: f32) {
        self.stream.borrow_mut().semantic_line(format!(
            "modulateOpacity opacity={}",
            float_to_string(opacity)
        ));
    }

    fn modulate_color(&mut self, color: ColorInt, replace: bool) {
        self.stream.borrow_mut().semantic_line(format!(
            "modulateColor color=0x{color:08x} replace={}",
            u8::from(replace)
        ));
    }
}

fn recording_path(path: &dyn RenderPath) -> &RecordingRenderPath {
    path.as_any()
        .downcast_ref::<RecordingRenderPath>()
        .expect("RecordingRenderer requires RecordingRenderPath")
}

fn recording_paint(paint: &dyn RenderPaint) -> &RecordingRenderPaint {
    paint
        .as_any()
        .downcast_ref::<RecordingRenderPaint>()
        .expect("RecordingRenderer requires RecordingRenderPaint")
}

fn image_id(image: Option<&dyn RenderImage>) -> u64 {
    image
        .and_then(|image| image.as_any().downcast_ref::<RecordingRenderImage>())
        .map(|image| image.id)
        .unwrap_or(0)
}

fn image_snapshot(image: Option<&dyn RenderImage>) -> Option<RecordingImageSnapshot> {
    image
        .and_then(|image| image.as_any().downcast_ref::<RecordingRenderImage>())
        .map(RecordingRenderImage::snapshot)
}

fn buffer_id(buffer: Option<&dyn RenderBuffer>) -> u64 {
    buffer
        .and_then(|buffer| buffer.as_any().downcast_ref::<RecordingRenderBuffer>())
        .map(|buffer| buffer.id)
        .unwrap_or(0)
}

fn buffer_snapshot(buffer: Option<&dyn RenderBuffer>) -> Option<RecordingBufferSnapshot> {
    buffer
        .and_then(|buffer| buffer.as_any().downcast_ref::<RecordingRenderBuffer>())
        .map(RecordingRenderBuffer::snapshot)
}

#[derive(Debug, Default)]
struct CanonicalResourceIds {
    raw_to_canonical: crate::compact_hash_map::CompactU64HashMap<u64, u64>,
}

impl CanonicalResourceIds {
    fn canonicalize(&mut self, raw: u64) -> u64 {
        if raw == 0 {
            return 0;
        }
        if let Some(canonical) = self.raw_to_canonical.get(&raw) {
            return *canonical;
        }

        let canonical = self.raw_to_canonical.len() as u64 + 1;
        self.raw_to_canonical.insert(raw, canonical);
        canonical
    }
}

#[derive(Debug, Default)]
struct CanonicalRecordingIds {
    paths: CanonicalResourceIds,
    paints: CanonicalResourceIds,
    shaders: CanonicalResourceIds,
    images: CanonicalResourceIds,
    buffers: CanonicalResourceIds,
}

fn canonicalize_recording_commands(commands: &[SemanticRecordingCommand]) -> String {
    let mut ids = CanonicalRecordingIds::default();
    let mut canonical = String::from("nuxie-canonical-recording-v1\n");

    for command in commands {
        match command {
            SemanticRecordingCommand::DrawImageMeshInstanced {
                image,
                sampler,
                vertices,
                uv_coords,
                indices,
                vertex_count,
                index_count,
                instances,
            } => {
                canonical.push_str("drawImageMeshInstanced image=");
                write_canonical_image(&mut canonical, image.as_ref(), &mut ids.images);
                canonical.push_str(" sampler=");
                canonical.push_str(&sampler_to_string(*sampler));
                canonical.push_str(" vertices=");
                write_canonical_buffer(&mut canonical, vertices.as_ref(), &mut ids.buffers);
                canonical.push_str(" uvs=");
                write_canonical_buffer(&mut canonical, uv_coords.as_ref(), &mut ids.buffers);
                canonical.push_str(" indices=");
                write_canonical_buffer(&mut canonical, indices.as_ref(), &mut ids.buffers);
                write!(
                    canonical,
                    " vertexCount={vertex_count} indexCount={index_count} instances={}",
                    mesh_instances_to_string(instances)
                )
                .expect("writing to String");
            }
            SemanticRecordingCommand::Line(line) => canonical.push_str(line),
            SemanticRecordingCommand::DrawPath { path, paint } => {
                canonical.push_str("drawPath path=");
                write_canonical_path(&mut canonical, path, &mut ids.paths);
                canonical.push_str(" paint=");
                write_canonical_paint(&mut canonical, paint, &mut ids.paints, &mut ids.shaders);
            }
            SemanticRecordingCommand::ClipPath(path) => {
                canonical.push_str("clipPath path=");
                write_canonical_path(&mut canonical, path, &mut ids.paths);
            }
            SemanticRecordingCommand::DrawImage {
                image,
                sampler,
                blend_mode,
                opacity,
            } => {
                canonical.push_str("drawImage image=");
                write_canonical_image(&mut canonical, image.as_ref(), &mut ids.images);
                canonical.push_str(" sampler=");
                canonical.push_str(&sampler_to_string(*sampler));
                write!(canonical, " blendMode={} opacity=", *blend_mode as u8)
                    .expect("writing to a String cannot fail");
                write_float(&mut canonical, *opacity);
            }
            SemanticRecordingCommand::DrawImageMesh {
                image,
                sampler,
                vertices,
                uv_coords,
                indices,
                vertex_count,
                index_count,
                blend_mode,
                opacity,
            } => {
                canonical.push_str("drawImageMesh image=");
                write_canonical_image(&mut canonical, image.as_ref(), &mut ids.images);
                canonical.push_str(" sampler=");
                canonical.push_str(&sampler_to_string(*sampler));
                canonical.push_str(" vertices=");
                write_canonical_buffer(&mut canonical, vertices.as_ref(), &mut ids.buffers);
                canonical.push_str(" uvs=");
                write_canonical_buffer(&mut canonical, uv_coords.as_ref(), &mut ids.buffers);
                canonical.push_str(" indices=");
                write_canonical_buffer(&mut canonical, indices.as_ref(), &mut ids.buffers);
                write!(
                    canonical,
                    " vertexCount={vertex_count} indexCount={index_count} blendMode={} opacity=",
                    *blend_mode as u8
                )
                .expect("writing to a String cannot fail");
                write_float(&mut canonical, *opacity);
            }
        }
        canonical.push('\n');
    }

    canonical
}

fn write_canonical_path(
    out: &mut String,
    path: &RecordingPathSnapshot,
    ids: &mut CanonicalResourceIds,
) {
    write!(
        out,
        "{{id={},fillRule={},path=",
        ids.canonicalize(path.id),
        path.fill_rule as u8
    )
    .expect("writing to a String cannot fail");
    write_raw_path(out, &path.raw_path);
    out.push('}');
}

fn write_canonical_paint(
    out: &mut String,
    paint: &RecordingPaintSnapshot,
    paint_ids: &mut CanonicalResourceIds,
    shader_ids: &mut CanonicalResourceIds,
) {
    write!(out, "{{id={},style=", paint_ids.canonicalize(paint.id))
        .expect("writing to a String cannot fail");
    out.push_str(match paint.style {
        RenderPaintStyle::Stroke => "stroke",
        RenderPaintStyle::Fill => "fill",
    });
    out.push_str(",color=");
    write_color(out, paint.color);
    out.push_str(",thickness=");
    write_float(out, paint.thickness);
    write!(
        out,
        ",join={},cap={},feather=",
        paint.join as u32, paint.cap as u32
    )
    .expect("writing to a String cannot fail");
    write_float(out, paint.feather);
    write!(out, ",blendMode={},shader=", paint.blend_mode as u8)
        .expect("writing to a String cannot fail");
    write_canonical_shader(out, paint.shader.as_ref(), shader_ids);
    write_paint_shader_transform(out, paint.shader_transform);
    out.push('}');
}

fn write_paint_shader_transform(out: &mut String, transform: Mat2D) {
    if transform != Mat2D::IDENTITY {
        out.push_str(",shaderTransform=[");
        for (i, value) in transform.0.into_iter().enumerate() {
            if i != 0 {
                out.push(',');
            }
            write_float(out, value);
        }
        out.push(']');
    }
}

fn write_canonical_shader(
    out: &mut String,
    shader: Option<&RecordingShaderSnapshot>,
    ids: &mut CanonicalResourceIds,
) {
    let Some(shader) = shader else {
        out.push('0');
        return;
    };
    write!(out, "{{id={},", ids.canonicalize(shader.id)).expect("writing to a String cannot fail");
    match &shader.gradient {
        RecordingGradientSnapshot::Linear {
            sx,
            sy,
            ex,
            ey,
            colors,
            stops,
        } => {
            out.push_str("kind=linear,start=(");
            write_float(out, *sx);
            out.push(',');
            write_float(out, *sy);
            out.push_str("),end=(");
            write_float(out, *ex);
            out.push(',');
            write_float(out, *ey);
            out.push_str("),stops=[");
            write_stops(out, colors, stops);
        }
        RecordingGradientSnapshot::Radial {
            cx,
            cy,
            radius,
            colors,
            stops,
        } => {
            out.push_str("kind=radial,center=(");
            write_float(out, *cx);
            out.push(',');
            write_float(out, *cy);
            out.push_str("),radius=");
            write_float(out, *radius);
            out.push_str(",stops=[");
            write_stops(out, colors, stops);
        }
    }
    out.push_str("]}");
}

fn write_canonical_image(
    out: &mut String,
    image: Option<&RecordingImageSnapshot>,
    ids: &mut CanonicalResourceIds,
) {
    let Some(image) = image else {
        out.push('0');
        return;
    };
    write!(
        out,
        "{{id={},width={},height={},data={}}}",
        ids.canonicalize(image.id),
        image.width,
        image.height,
        hex_bytes(&image.data)
    )
    .expect("writing to a String cannot fail");
}

fn write_canonical_buffer(
    out: &mut String,
    buffer: Option<&RecordingBufferSnapshot>,
    ids: &mut CanonicalResourceIds,
) {
    let Some(buffer) = buffer else {
        out.push('0');
        return;
    };
    write!(
        out,
        "{{id={},type={},flags={},size={},data={}}}",
        ids.canonicalize(buffer.id),
        buffer.buffer_type as u8,
        buffer.flags as u8,
        buffer.bytes.len(),
        hex_bytes(&buffer.bytes)
    )
    .expect("writing to a String cannot fail");
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
    })
}

fn write_stops(out: &mut String, colors: &[ColorInt], stops: &[f32]) {
    for (index, (color, stop)) in colors.iter().zip(stops).enumerate() {
        if index != 0 {
            out.push(',');
        }
        out.push_str("{color=");
        write_color(out, *color);
        out.push_str(",stop=");
        write_float(out, *stop);
        out.push('}');
    }
}

fn write_raw_path(out: &mut String, path: &RawPath) {
    out.push_str("{verbs=[");
    for (index, verb) in path.verbs().iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        out.push_str(match verb {
            PathVerb::Move => "move",
            PathVerb::Line => "line",
            PathVerb::Quad => "quad",
            PathVerb::Cubic => "cubic",
            PathVerb::Close => "close",
        });
    }
    out.push_str("],points=[");
    for (index, point) in path.points().iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        out.push('(');
        write_float(out, point.x);
        out.push(',');
        write_float(out, point.y);
        out.push(')');
    }
    out.push_str("]}");
}

fn mesh_instances_to_string(instances: &[ImageMeshInstanceData]) -> String {
    let values = instances
        .iter()
        .map(|instance| {
            format!(
                "{{transform={},uvTranslate=[{},{}],uvScale=[{},{}],opacity={},additiveness={}}}",
                mat_to_string(instance.transform),
                float_to_string(instance.uv_translate[0]),
                float_to_string(instance.uv_translate[1]),
                float_to_string(instance.uv_scale[0]),
                float_to_string(instance.uv_scale[1]),
                float_to_string(instance.opacity),
                float_to_string(instance.additiveness),
            )
        })
        .collect::<Vec<_>>();
    format!("[{}]", values.join(","))
}

fn sampler_to_string(sampler: ImageSampler) -> String {
    format!(
        "{{wrapX={},wrapY={},filter={},key={}}}",
        sampler.wrap_x as u8,
        sampler.wrap_y as u8,
        sampler.filter as u8,
        sampler.as_key()
    )
}

fn mat_to_string(mat: Mat2D) -> String {
    let mut out = String::from("[");
    for (index, value) in mat.0.into_iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        write_float(&mut out, value);
    }
    out.push(']');
    out
}

fn write_color(out: &mut String, color: ColorInt) {
    write!(out, "0x{color:08x}").expect("writing to a String cannot fail");
}

/// One reported event for the golden side-channel
/// (docs/side-channel-format.md). Mirrors the C++ runner's SideChannelEvent
/// in tools/golden-runner/recording_renderer.hpp.
#[derive(Debug, Clone, Default)]
pub struct SideChannelEvent {
    pub core_type: u32,
    pub name: String,
    pub delay: f32,
    /// `Some((url, target))` only for OpenUrlEvent.
    pub url_target: Option<(String, String)>,
    pub properties: Vec<SideChannelEventProperty>,
}

#[derive(Debug, Clone)]
pub struct SideChannelEventProperty {
    pub name: String,
    pub value: SideChannelEventPropertyValue,
}

#[derive(Debug, Clone)]
pub enum SideChannelEventPropertyValue {
    Number(f32),
    Bool(bool),
    String(String),
    Color(u32),
    Uint(u64),
}

/// Complete incremental semantic tree payload for the golden side-channel.
/// Mirrors the pinned C++ `SemanticsDiff` without making render-api depend on
/// the runtime crate.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SideChannelSemanticsDiff {
    pub frame_number: u64,
    pub tree_version: u64,
    pub root_id: u32,
    pub removed: Vec<u32>,
    pub added: Vec<SideChannelSemanticsNode>,
    pub moved: Vec<SideChannelSemanticsNode>,
    pub children_updated: Vec<SideChannelSemanticsChildrenUpdate>,
    pub updated_semantic: Vec<SideChannelSemanticsNode>,
    pub updated_geometry: Vec<SideChannelSemanticsBoundsUpdate>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SideChannelSemanticsNode {
    pub id: u32,
    pub role: u32,
    pub label: String,
    pub value: String,
    pub hint: String,
    pub state_flags: u32,
    pub trait_flags: u32,
    pub heading_level: u32,
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
    pub parent_id: i32,
    pub sibling_index: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SideChannelSemanticsChildrenUpdate {
    pub parent_id: i32,
    pub child_ids: Vec<u32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SideChannelSemanticsBoundsUpdate {
    pub id: u32,
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

fn write_u32_list(out: &mut String, values: &[u32]) {
    for (index, value) in values.iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        write!(out, "{value}").expect("writing to a String cannot fail");
    }
}

fn write_semantics_bounds(out: &mut String, min_x: f32, min_y: f32, max_x: f32, max_y: f32) {
    write_float(out, min_x);
    out.push(',');
    write_float(out, min_y);
    out.push(',');
    write_float(out, max_x);
    out.push(',');
    write_float(out, max_y);
}

fn semantics_nodes_line(kind: &str, nodes: &[SideChannelSemanticsNode]) -> String {
    let mut line = format!("semantics {kind} nodes=[");
    for (index, node) in nodes.iter().enumerate() {
        if index != 0 {
            line.push(',');
        }
        write!(
            line,
            "{{id={},role={},label={},value={},hint={},stateFlags={},traitFlags={},headingLevel={},bounds=(",
            node.id,
            node.role,
            quoted_string(&node.label),
            quoted_string(&node.value),
            quoted_string(&node.hint),
            node.state_flags,
            node.trait_flags,
            node.heading_level,
        )
        .expect("writing to a String cannot fail");
        write_semantics_bounds(&mut line, node.min_x, node.min_y, node.max_x, node.max_y);
        write!(
            line,
            "),parentId={},siblingIndex={}}}",
            node.parent_id, node.sibling_index
        )
        .expect("writing to a String cannot fail");
    }
    line.push(']');
    line
}

fn quoted_string(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::new();
    for byte in bytes {
        write!(out, "{byte:02x}").expect("writing to a String cannot fail");
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodedImageFormat {
    Png,
    Jpeg,
    WebP,
}

impl EncodedImageFormat {
    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::WebP => "image/webp",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodedImageMetadata {
    pub format: EncodedImageFormat,
    pub width: u32,
    pub height: u32,
}

/// Inspect the encoded raster formats supported by the pure-Rust renderer.
/// This reads only bounded header/chunk metadata and does not allocate a
/// decoded pixel buffer.
#[must_use]
pub fn encoded_image_metadata(bytes: &[u8]) -> Option<EncodedImageMetadata> {
    let (format, (width, height)) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        (EncodedImageFormat::Png, png_dimensions(bytes)?)
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        (EncodedImageFormat::Jpeg, jpeg_dimensions(bytes)?)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        (EncodedImageFormat::WebP, webp_dimensions(bytes)?)
    } else {
        return None;
    };
    if width == 0 || height == 0 {
        return None;
    }
    Some(EncodedImageMetadata {
        format,
        width,
        height,
    })
}

fn encoded_image_dimensions(bytes: &[u8]) -> (u32, u32) {
    encoded_image_metadata(bytes)
        .map(|metadata| (metadata.width, metadata.height))
        .unwrap_or((0, 0))
}

fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 24 || &bytes[..8] != PNG_SIGNATURE || &bytes[12..16] != b"IHDR" {
        return None;
    }
    Some((read_be_u32(bytes, 16)?, read_be_u32(bytes, 20)?))
}

fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xff || bytes[1] != 0xd8 {
        return None;
    }

    let mut offset = 2usize;
    while offset + 4 <= bytes.len() {
        while offset < bytes.len() && bytes[offset] != 0xff {
            offset += 1;
        }
        while offset < bytes.len() && bytes[offset] == 0xff {
            offset += 1;
        }
        let marker = *bytes.get(offset)?;
        offset += 1;
        if marker == 0xd9 || marker == 0xda {
            break;
        }
        if (0xd0..=0xd7).contains(&marker) {
            continue;
        }

        let segment_length = usize::from(read_be_u16(bytes, offset)?);
        if segment_length < 2 || offset + segment_length > bytes.len() {
            break;
        }
        if jpeg_start_of_frame(marker) && segment_length >= 7 {
            let height = u32::from(read_be_u16(bytes, offset + 3)?);
            let width = u32::from(read_be_u16(bytes, offset + 5)?);
            return Some((width, height));
        }
        offset += segment_length;
    }

    None
}

fn jpeg_start_of_frame(marker: u8) -> bool {
    (0xc0..=0xc3).contains(&marker)
        || (0xc5..=0xc7).contains(&marker)
        || (0xc9..=0xcb).contains(&marker)
        || (0xcd..=0xcf).contains(&marker)
}

fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 20 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return None;
    }

    let mut offset = 12usize;
    while offset + 8 <= bytes.len() {
        let chunk_data = offset + 8;
        let chunk_size = usize::try_from(read_le_u32(bytes, offset + 4)?).ok()?;
        let chunk_end = chunk_data.checked_add(chunk_size)?;
        if chunk_end > bytes.len() {
            break;
        }

        if &bytes[offset..offset + 4] == b"VP8X" && chunk_size >= 10 {
            return Some((
                read_le_u24(bytes, chunk_data + 4)? + 1,
                read_le_u24(bytes, chunk_data + 7)? + 1,
            ));
        }
        if &bytes[offset..offset + 4] == b"VP8L" && chunk_size >= 5 && bytes[chunk_data] == 0x2f {
            let width = 1
                + u32::from(bytes[chunk_data + 1])
                + (u32::from(bytes[chunk_data + 2] & 0x3f) << 8);
            let height = 1
                + u32::from(bytes[chunk_data + 2] >> 6)
                + (u32::from(bytes[chunk_data + 3]) << 2)
                + (u32::from(bytes[chunk_data + 4] & 0x0f) << 10);
            return Some((width, height));
        }
        if &bytes[offset..offset + 4] == b"VP8 "
            && chunk_size >= 10
            && &bytes[chunk_data + 3..chunk_data + 6] == b"\x9d\x01\x2a"
        {
            return Some((
                u32::from(read_le_u16(bytes, chunk_data + 6)? & 0x3fff),
                u32::from(read_le_u16(bytes, chunk_data + 8)? & 0x3fff),
            ));
        }

        offset = chunk_end.checked_add(chunk_size & 1)?;
    }

    None
}

fn read_be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn read_be_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn read_le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn read_le_u24(bytes: &[u8], offset: usize) -> Option<u32> {
    let bytes = bytes.get(offset..offset + 3)?;
    Some(u32::from(bytes[0]) | (u32::from(bytes[1]) << 8) | (u32::from(bytes[2]) << 16))
}

fn read_le_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn float_to_string(value: f32) -> String {
    let mut out = String::new();
    write_float(&mut out, value);
    out
}

fn write_float(out: &mut String, value: f32) {
    // C++ RecordingRenderer uses iostream defaultfloat with float max_digits10.
    // Nine significant digits round-trip every f32. Formatting one digit before
    // the decimal and eight after it first also pins the rounding carry before
    // applying defaultfloat's fixed/scientific threshold and zero trimming.
    if value.is_nan() {
        out.push_str("nan");
        return;
    }
    if value == f32::INFINITY {
        out.push_str("inf");
        return;
    }
    if value == f32::NEG_INFINITY {
        out.push_str("-inf");
        return;
    }

    let scientific = format!("{value:.8e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("Rust scientific float formatting always emits an exponent");
    let exponent = exponent
        .parse::<i32>()
        .expect("Rust scientific float formatting emits a decimal exponent");
    let negative = mantissa.starts_with('-');
    let mantissa = mantissa.strip_prefix('-').unwrap_or(mantissa);
    let mut digits = mantissa
        .bytes()
        .filter(|byte| *byte != b'.')
        .collect::<Vec<_>>();
    while digits.len() > 1 && digits.last() == Some(&b'0') {
        digits.pop();
    }

    if negative {
        out.push('-');
    }
    if (-4..9).contains(&exponent) {
        if exponent < 0 {
            out.push_str("0.");
            for _ in 0..(-exponent - 1) {
                out.push('0');
            }
            for digit in digits {
                out.push(char::from(digit));
            }
        } else {
            let integer_digits =
                usize::try_from(exponent + 1).expect("nonnegative decimal exponent fits usize");
            for (index, digit) in digits.iter().enumerate() {
                if index == integer_digits {
                    out.push('.');
                }
                out.push(char::from(*digit));
            }
            if digits.len() < integer_digits {
                for _ in digits.len()..integer_digits {
                    out.push('0');
                }
            }
        }
    } else {
        out.push(char::from(digits[0]));
        if digits.len() > 1 {
            out.push('.');
            for digit in &digits[1..] {
                out.push(char::from(*digit));
            }
        }
        out.push('e');
        if exponent < 0 {
            out.push('-');
        } else {
            out.push('+');
        }
        let magnitude = exponent.unsigned_abs();
        if magnitude < 10 {
            out.push('0');
        }
        write!(out, "{magnitude}").expect("writing to a String cannot fail");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mat2d_point_transform_preserves_pinned_cpp_operator_contraction_bits() {
        // Literal outputs from the pinned arm64 C++ matrix-vector operator,
        // compiled with `-O3 -ffp-contract=on`.
        let contraction = Mat2D([1.000_000_1, 1.000_000_1, 1.000_000_1, 1.000_000_1, 0.0, 0.0]);
        let transformed =
            contraction.transform_point(Vec2D::new(std::f32::consts::PI, -2.718_281_7));
        assert_eq!(
            [transformed.x.to_bits(), transformed.y.to_bits()],
            [0x3ed8_bc3d, 0x3ed8_bc3d]
        );

        // This oracle also proves translation remains a separate final add,
        // rather than using RawPath/Mat2D::mapPoints' nested FMA grouping.
        let translation_grouping = Mat2D([
            f32::from_bits(0xbf18_5aa5),
            f32::from_bits(0xbf18_5aa5),
            f32::from_bits(0x3f5b_24a3),
            f32::from_bits(0x3f5b_24a3),
            f32::from_bits(0x3f20_f4c4),
            f32::from_bits(0x3f20_f4c4),
        ]);
        let transformed = translation_grouping.transform_point(Vec2D::new(
            f32::from_bits(0xbf33_ac98),
            f32::from_bits(0x3f3a_0788),
        ));
        assert_eq!(
            [transformed.x.to_bits(), transformed.y.to_bits()],
            [0x3fd5_90f7, 0x3fd5_90f7]
        );

        // ARM64's final fadd preserves its left operand's qNaN payload. The
        // pinned operator places translation on that side of the final add.
        let linear_nan = f32::from_bits(0x7fc0_aaaa);
        let translation_nan = f32::from_bits(0x7fc0_bbbb);
        let transformed = Mat2D([
            linear_nan,
            linear_nan,
            0.0,
            0.0,
            translation_nan,
            translation_nan,
        ])
        .transform_point(Vec2D::new(1.0, 1.0));
        assert_eq!(
            [transformed.x.to_bits(), transformed.y.to_bits()],
            [0x7fc0_bbbb, 0x7fc0_bbbb],
            "expected qNaN payload bits captured from pinned ARM64 C++"
        );
    }

    #[test]
    fn encoded_image_metadata_reports_supported_raster_identity() {
        let mut png = vec![0; 24];
        png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        png[12..16].copy_from_slice(b"IHDR");
        png[16..20].copy_from_slice(&3_u32.to_be_bytes());
        png[20..24].copy_from_slice(&5_u32.to_be_bytes());
        assert_eq!(
            encoded_image_metadata(&png),
            Some(EncodedImageMetadata {
                format: EncodedImageFormat::Png,
                width: 3,
                height: 5,
            })
        );
        assert_eq!(EncodedImageFormat::Png.content_type(), "image/png");
        assert_eq!(encoded_image_metadata(b"not an encoded image"), None);
    }

    #[test]
    fn raw_path_mutation_ids_track_object_snapshots() {
        let mut first = RawPath::new();
        let second = RawPath::new();
        assert_ne!(first.mutation_id(), second.mutation_id());

        first.move_to(1.0, 2.0);
        let snapshot = first.clone();
        assert_eq!(first.mutation_id(), snapshot.mutation_id());

        first.reserve(8, 8);
        assert_eq!(first.mutation_id(), snapshot.mutation_id());
        first.line_to(3.0, 4.0);
        assert_ne!(first.mutation_id(), snapshot.mutation_id());

        let mut distinct_object = snapshot.clone();
        distinct_object.renew_mutation_id();
        assert_eq!(distinct_object, snapshot);
        assert_ne!(distinct_object.mutation_id(), snapshot.mutation_id());
    }

    #[test]
    fn raw_path_bounds_use_the_shared_pinned_aabb_extrema_contracts() {
        let mut signed_zero = RawPath::new();
        signed_zero.move_to(0.0, 0.0);
        signed_zero.line_to(-0.0, -0.0);
        let bounds = signed_zero.bounds().expect("nonempty path has bounds");
        assert_eq!(bounds.min_x.to_bits(), (-0.0_f32).to_bits());
        assert_eq!(bounds.min_y.to_bits(), (-0.0_f32).to_bits());
        assert_eq!(bounds.max_x.to_bits(), 0.0_f32.to_bits());
        assert_eq!(bounds.max_y.to_bits(), 0.0_f32.to_bits());

        let mut first_nan = RawPath::new();
        first_nan.move_to(f32::NAN, f32::NAN);
        first_nan.line_to(2.0, 3.0);
        let bounds = first_nan.bounds().expect("nonempty path has bounds");
        assert_eq!(bounds, Aabb::new(2.0, 3.0, 2.0, 3.0));

        let mut second_nan = RawPath::new();
        second_nan.move_to(2.0, 3.0);
        second_nan.line_to(f32::NAN, f32::NAN);
        assert_eq!(second_nan.bounds(), Some(Aabb::new(2.0, 3.0, 2.0, 3.0)));

        // Odd point counts seed duplicated lanes from point zero, then fold
        // pairs. This catches replacing the source lane algorithm with a
        // scalar point-at-a-time reduction.
        let mut odd = RawPath::new();
        odd.move_to(f32::from_bits(0x7fc0_1111), -0.0);
        odd.line_to(4.0, 0.0);
        odd.line_to(2.0, 8.0);
        let bounds = odd.bounds().expect("odd path bounds");
        assert_eq!(
            [
                bounds.min_x.to_bits(),
                bounds.min_y.to_bits(),
                bounds.max_x.to_bits(),
                bounds.max_y.to_bits(),
            ],
            [
                2.0_f32.to_bits(),
                (-0.0_f32).to_bits(),
                4.0_f32.to_bits(),
                8.0_f32.to_bits()
            ]
        );

        let mut reversed_zero = RawPath::new();
        reversed_zero.move_to(-0.0, -0.0);
        reversed_zero.line_to(0.0, 0.0);
        let bounds = reversed_zero.bounds().expect("two-point zero bounds");
        assert_eq!(
            [
                bounds.min_x.to_bits(),
                bounds.min_y.to_bits(),
                bounds.max_x.to_bits(),
                bounds.max_y.to_bits(),
            ],
            [
                (-0.0_f32).to_bits(),
                (-0.0_f32).to_bits(),
                0.0_f32.to_bits(),
                0.0_f32.to_bits(),
            ]
        );

        let mut infinities = RawPath::new();
        infinities.move_to(f32::NEG_INFINITY, f32::INFINITY);
        infinities.line_to(f32::INFINITY, f32::NEG_INFINITY);
        let bounds = infinities.bounds().expect("infinite bounds");
        assert_eq!(
            [
                bounds.min_x.to_bits(),
                bounds.min_y.to_bits(),
                bounds.max_x.to_bits(),
                bounds.max_y.to_bits(),
            ],
            [
                f32::NEG_INFINITY.to_bits(),
                f32::NEG_INFINITY.to_bits(),
                f32::INFINITY.to_bits(),
                f32::INFINITY.to_bits(),
            ]
        );

        let mut precise_nan = RawPath::new();
        precise_nan.move_to(f32::NAN, f32::NAN);
        assert_eq!(precise_nan.precise_bounds(), Some(Aabb::for_expansion()),);
    }

    #[test]
    fn map_bounding_box_preserves_pinned_pair_lanes_and_nonfinite_normalization() {
        let signed_zero_translation = Mat2D([1.0, 0.0, 0.0, 1.0, -0.0, -0.0]);
        let forward = signed_zero_translation
            .map_bounding_box(&[Vec2D::new(0.0, 0.0), Vec2D::new(-0.0, -0.0)]);
        assert_eq!(
            [
                forward.min_x.to_bits(),
                forward.min_y.to_bits(),
                forward.max_x.to_bits(),
                forward.max_y.to_bits(),
            ],
            [
                (-0.0_f32).to_bits(),
                (-0.0_f32).to_bits(),
                0.0_f32.to_bits(),
                0.0_f32.to_bits(),
            ]
        );

        let reverse = signed_zero_translation
            .map_bounding_box(&[Vec2D::new(-0.0, -0.0), Vec2D::new(0.0, 0.0)]);
        assert_eq!(
            [
                reverse.min_x.to_bits(),
                reverse.min_y.to_bits(),
                reverse.max_x.to_bits(),
                reverse.max_y.to_bits(),
            ],
            [
                (-0.0_f32).to_bits(),
                (-0.0_f32).to_bits(),
                0.0_f32.to_bits(),
                0.0_f32.to_bits(),
            ]
        );

        let infinite_x = Mat2D([f32::INFINITY, 0.0, 0.0, 1.0, 19.0, 23.0])
            .map_bounds(Aabb::new(0.0, 0.0, 1.0, 1.0));
        assert_eq!(
            [
                infinite_x.min_x.to_bits(),
                infinite_x.min_y.to_bits(),
                infinite_x.max_x.to_bits(),
                infinite_x.max_y.to_bits(),
            ],
            [0; 4],
            "pinned source normalizes the nonfinite linear result before translation"
        );
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic]
    fn map_bounding_box_retains_pinned_post_translation_extent_assertions() {
        Mat2D([1.0, 0.0, 0.0, 1.0, f32::INFINITY, 0.0])
            .map_bounding_box(&[Vec2D::new(0.0, 0.0), Vec2D::new(1.0, 1.0)]);
    }

    #[test]
    fn float_aabb_repr_c_runtime_layout_matches_four_contiguous_floats() {
        let bounds = Aabb::new(1.25, -2.5, 3.75, -4.5);
        assert_eq!(std::mem::size_of::<Aabb>(), 4 * std::mem::size_of::<f32>());
        assert_eq!(std::mem::align_of::<Aabb>(), std::mem::align_of::<f32>());
        assert_eq!(std::mem::offset_of!(Aabb, min_x), 0);
        assert_eq!(std::mem::offset_of!(Aabb, min_y), 4);
        assert_eq!(std::mem::offset_of!(Aabb, max_x), 8);
        assert_eq!(std::mem::offset_of!(Aabb, max_y), 12);
        let floats = unsafe { std::slice::from_raw_parts((&raw const bounds).cast::<f32>(), 4) };
        assert_eq!(floats, &[1.25, -2.5, 3.75, -4.5]);
    }

    #[test]
    fn raw_path_helper_direction_and_empty_poly_match_the_pinned_source() {
        let bounds = Aabb::new(-3.0, -6.0, 3.0, 6.0);
        let mut clockwise = RawPath::new();
        clockwise.add_oval_with_direction(bounds, PathDirection::Clockwise);
        let mut counterclockwise = RawPath::new();
        counterclockwise.add_oval_with_direction(bounds, PathDirection::Counterclockwise);
        assert_eq!(clockwise.verbs(), counterclockwise.verbs());
        assert_eq!(
            counterclockwise.points(),
            clockwise.points().iter().rev().copied().collect::<Vec<_>>()
        );

        let mut rectangle = RawPath::new();
        rectangle.add_rect_with_direction(bounds, PathDirection::Counterclockwise);
        assert_eq!(
            rectangle.points(),
            &[
                Vec2D::new(-3.0, -6.0),
                Vec2D::new(-3.0, 6.0),
                Vec2D::new(3.0, 6.0),
                Vec2D::new(3.0, -6.0),
            ]
        );

        let mut empty_poly = RawPath::new();
        let mutation_id = empty_poly.mutation_id();
        empty_poly.add_poly(&[], true);
        assert!(empty_poly.verbs().is_empty());
        assert!(empty_poly.points().is_empty());
        assert_eq!(empty_poly.mutation_id(), mutation_id);
    }

    #[test]
    fn raw_path_rebuild_preserves_geometry_and_renews_snapshot_identity() {
        fn build_fixture(path: &mut RawPathBuilder<'_>) {
            path.line_to(1.0, 2.0);
            path.cubic_to(3.0, 4.0, 5.0, 6.0, 7.0, 8.0);
            path.close();
            path.close();
            path.line_to(9.0, 10.0);
            path.quad_to(11.0, 12.0, 13.0, 14.0);
        }

        let mut expected = RawPath::new();
        expected.line_to(1.0, 2.0);
        expected.cubic_to(3.0, 4.0, 5.0, 6.0, 7.0, 8.0);
        expected.close();
        expected.close();
        expected.line_to(9.0, 10.0);
        expected.quad_to(11.0, 12.0, 13.0, 14.0);

        let mut rebuilt = RawPath::new();
        let empty_mutation_id = rebuilt.mutation_id();
        rebuilt.rebuild(7, 9, build_fixture);

        assert_eq!(rebuilt, expected);
        assert_ne!(rebuilt.mutation_id(), empty_mutation_id);

        let first_populated_mutation_id = rebuilt.mutation_id();
        rebuilt.rebuild(7, 9, build_fixture);
        assert_eq!(rebuilt, expected);
        assert_ne!(rebuilt.mutation_id(), first_populated_mutation_id);

        let populated_snapshot = rebuilt.clone();
        rebuilt.rebuild(0, 0, |_| {});
        assert!(rebuilt.verbs().is_empty());
        assert!(rebuilt.points().is_empty());
        assert_ne!(rebuilt.mutation_id(), populated_snapshot.mutation_id());
        assert_eq!(populated_snapshot, expected);
    }

    #[test]
    fn raw_path_verb_counts_track_every_mutation() {
        // Upstream raw_path_test.cpp, with consuming Rust moves represented
        // by take and API geometry adapters spelled out where needed.
        fn check(path: &RawPath) {
            for verb in [
                PathVerb::Move,
                PathVerb::Line,
                PathVerb::Quad,
                PathVerb::Cubic,
                PathVerb::Close,
            ] {
                let expected = path.verbs().iter().filter(|&&v| v == verb).count();
                assert_eq!(path.verb_count(verb), expected);
                assert_eq!(path.as_ref().verb_count(verb), expected);
                assert_eq!(
                    RawPathRef::new(path.verbs(), path.points()).verb_count(verb),
                    expected
                );
            }
        }

        let mut path = RawPath::new();
        check(&path);
        path.line_to(1.0, 1.0);
        path.quad_to(2.0, 2.0, 3.0, 0.0);
        path.cubic_to(4.0, 4.0, 5.0, 4.0, 6.0, 0.0);
        path.close();
        path.close();
        path.add_rect(Aabb::new(0.0, 0.0, 10.0, 10.0));
        path.add_oval(Aabb::new(0.0, 0.0, 10.0, 10.0));
        let poly = [
            Vec2D::new(0.0, 0.0),
            Vec2D::new(5.0, 0.0),
            Vec2D::new(5.0, 5.0),
        ];
        path.add_poly(&poly, true);
        path.add_poly(&poly, false);
        // RawPath::quadToCubic's exact construction through this API's cubic.
        let start = *path.points().last().unwrap();
        let control = Vec2D::new(7.0, 7.0);
        let end = Vec2D::new(8.0, 0.0);
        let c0 = Vec2D::lerp(start, control, 2.0 / 3.0);
        let c1 = Vec2D::lerp(end, control, 2.0 / 3.0);
        path.cubic_to(c0.x, c0.y, c1.x, c1.y, end.x, end.y);
        check(&path);
        assert_eq!(path.verb_count(PathVerb::Move), 5);

        let mut copy = path.clone();
        check(&copy);
        let mut transformed = RawPath::new();
        transformed.add_path_with_transform(&path, Mat2D([2.0, 0.0, 0.0, 2.0, 1.0, 1.0]));
        check(&transformed);
        check(&RawPath::from_verbs_and_points(
            path.verbs().to_vec(),
            path.points().to_vec(),
        ));
        copy.add_path(&path, Mat2D::IDENTITY);
        check(&copy);
        // Upstream self-append first makes this same snapshot to avoid aliasing.
        copy.add_path(&copy.clone(), Mat2D::IDENTITY);
        check(&copy);
        copy.add_path_backwards(&path, Mat2D::IDENTITY);
        check(&copy);

        let mut degenerate = RawPath::new();
        degenerate.move_to(1.0, 1.0);
        degenerate.line_to(1.0, 1.0);
        degenerate.cubic_to(1.0, 1.0, 1.0, 1.0, 1.0, 1.0);
        degenerate.line_to(2.0, 2.0);
        degenerate.close();
        copy.add_path_backwards_with_transform(&degenerate, Mat2D::IDENTITY);
        check(&copy);
        degenerate.prune_empty_segments();
        check(&degenerate);
        assert_eq!(degenerate.verb_count(PathVerb::Cubic), 0);
        copy.swap(&mut degenerate);
        check(&copy);
        check(&degenerate);
        let mut moved = std::mem::take(&mut degenerate);
        check(&moved);
        check(&degenerate);
        assert_eq!(degenerate.verb_count(PathVerb::Move), 0);
        degenerate = std::mem::take(&mut moved);
        check(&degenerate);
        check(&moved);
        path.rewind();
        check(&path);
        copy.reset();
        check(&copy);

        // Host builder and borrowed append maintain the same count invariant.
        path.rebuild(4, 4, |builder| {
            builder.move_to(0.0, 0.0);
            builder.quad_to(1.0, 1.0, 2.0, 0.0);
            builder.line_to(3.0, 0.0);
            builder.close();
        });
        check(&path);
        copy.add_path_view(path.as_ref());
        check(&copy);
        copy.clone_from(&degenerate);
        check(&copy);
        path.rebuild(0, 0, |_| {});
        check(&path);
    }

    #[test]
    fn identity_path_appends_preserve_point_bits() {
        let mut source = RawPath::new();
        source.move_to(-0.0, -0.0);
        source.line_to(1.0, -0.0);

        let mut forward = RawPath::new();
        forward.add_path(&source, Mat2D::IDENTITY);
        assert_eq!(forward.points()[0].x.to_bits(), (-0.0_f32).to_bits());
        assert_eq!(forward.points()[0].y.to_bits(), (-0.0_f32).to_bits());
        assert_eq!(forward.points()[1].y.to_bits(), (-0.0_f32).to_bits());

        let mut backwards = RawPath::new();
        backwards.add_path_backwards(&source, Mat2D::IDENTITY);
        assert_eq!(backwards.points()[0].y.to_bits(), (-0.0_f32).to_bits());
        assert_eq!(backwards.points()[1].x.to_bits(), (-0.0_f32).to_bits());
        assert_eq!(backwards.points()[1].y.to_bits(), (-0.0_f32).to_bits());
    }

    #[test]
    fn borrowed_raw_path_views_reuse_source_slices_without_mutating_the_owner() {
        let source = RawPath::from_verbs_and_points(
            vec![PathVerb::Move, PathVerb::Line],
            vec![Vec2D::new(-0.0, 1.0), Vec2D::new(2.0, 3.0)],
        );
        let source_mutation_id = source.mutation_id();
        let view = source.as_ref();
        assert_eq!(view.verbs().as_ptr(), source.verbs().as_ptr());
        assert_eq!(view.points().as_ptr(), source.points().as_ptr());
        assert!(!view.empty());

        let mut destination = RawPath::new();
        let destination_mutation_id = destination.mutation_id();
        destination.add_path_view(view);
        assert_eq!(destination, source);
        assert_ne!(destination.mutation_id(), destination_mutation_id);
        assert_eq!(source.mutation_id(), source_mutation_id);

        let empty = RawPathRef::new(&[], &[]);
        assert!(empty.empty());
        let destination_mutation_id = destination.mutation_id();
        destination.add_path_view(empty);
        assert_eq!(destination.mutation_id(), destination_mutation_id);
        assert_eq!(destination, source);
    }

    #[test]
    fn borrowed_raw_path_bulk_append_preserves_all_verbs_and_exact_point_bits() {
        let verbs = [
            PathVerb::Move,
            PathVerb::Line,
            PathVerb::Quad,
            PathVerb::Cubic,
            PathVerb::Close,
        ];
        let points = [
            Vec2D::new(-0.0, 0.0),
            Vec2D::new(0.0, -0.0),
            Vec2D::new(f32::from_bits(0x7fc0_1234), f32::from_bits(0xffc0_4321)),
            Vec2D::new(f32::INFINITY, f32::NEG_INFINITY),
            Vec2D::new(f32::from_bits(1), f32::from_bits(0x8000_0001)),
            Vec2D::new(1.0, 2.0),
            Vec2D::new(3.0, 4.0),
        ];
        let mut destination = RawPath::new();
        destination.move_to(10.0, 20.0);
        destination.add_path_view(RawPathRef::new(&verbs, &points));

        assert_eq!(destination.verbs()[0], PathVerb::Move);
        assert_eq!(&destination.verbs()[1..], &verbs);
        assert_eq!(destination.points()[0], Vec2D::new(10.0, 20.0));
        assert_eq!(destination.points().len(), points.len() + 1);
        for (actual, expected) in destination.points()[1..].iter().zip(points) {
            assert_eq!(actual.x.to_bits(), expected.x.to_bits());
            assert_eq!(actual.y.to_bits(), expected.y.to_bits());
        }
    }

    #[test]
    fn non_null_identity_path_appends_run_cpp_map_points() {
        let mut source = RawPath::new();
        source.move_to(-0.0, -0.0);
        source.line_to(1.0, -0.0);

        let mut forward = RawPath::new();
        forward.add_path_with_transform(&source, Mat2D::IDENTITY);
        assert_eq!(forward.points()[0].x.to_bits(), 0.0_f32.to_bits());
        assert_eq!(forward.points()[0].y.to_bits(), 0.0_f32.to_bits());
        assert_eq!(forward.points()[1].y.to_bits(), 0.0_f32.to_bits());

        let mut backwards = RawPath::new();
        backwards.add_path_backwards_with_transform(&source, Mat2D::IDENTITY);
        assert_eq!(backwards.points()[0].y.to_bits(), 0.0_f32.to_bits());
        assert_eq!(backwards.points()[1].x.to_bits(), 0.0_f32.to_bits());
        assert_eq!(backwards.points()[1].y.to_bits(), 0.0_f32.to_bits());

        let mut signed_zero_segment = RawPath::new();
        signed_zero_segment.move_to(-0.0, -0.0);
        signed_zero_segment.line_to(0.0, 0.0);
        let mut null_matrix_backwards = RawPath::new();
        null_matrix_backwards.add_path_backwards(&signed_zero_segment, Mat2D::IDENTITY);
        assert_eq!(
            null_matrix_backwards.verbs(),
            &[PathVerb::Move, PathVerb::Line]
        );
        let mut non_null_matrix_backwards = RawPath::new();
        non_null_matrix_backwards
            .add_path_backwards_with_transform(&signed_zero_segment, Mat2D::IDENTITY);
        assert_eq!(non_null_matrix_backwards.verbs(), &[PathVerb::Move]);
    }

    #[test]
    fn raw_path_bulk_operations_leave_contour_bookkeeping_untouched() {
        let source = RawPath::from_verbs_and_points(
            vec![PathVerb::Move, PathVerb::Line],
            vec![Vec2D::new(4.0, 5.0), Vec2D::new(6.0, 7.0)],
        );

        let mut constructed = source.clone();
        constructed.close();
        constructed.line_to(8.0, 9.0);
        constructed.close();

        let mut appended = RawPath::new();
        appended.add_path(&source, Mat2D::IDENTITY);
        appended.close();
        appended.line_to(8.0, 9.0);
        appended.close();

        let mut borrowed = RawPath::new();
        borrowed.add_path_view(source.as_ref());
        borrowed.close();
        borrowed.line_to(8.0, 9.0);
        borrowed.close();

        let expected_verbs = [
            PathVerb::Move,
            PathVerb::Line,
            PathVerb::Move,
            PathVerb::Line,
            PathVerb::Close,
        ];
        let expected_points = [
            Vec2D::new(4.0, 5.0),
            Vec2D::new(6.0, 7.0),
            Vec2D::new(4.0, 5.0),
            Vec2D::new(8.0, 9.0),
        ];
        assert_eq!(constructed.verbs(), &expected_verbs);
        assert_eq!(constructed.points(), &expected_points);
        assert_eq!(appended.verbs(), &expected_verbs);
        assert_eq!(appended.points(), &expected_points);
        assert_eq!(borrowed.verbs(), &expected_verbs);
        assert_eq!(borrowed.points(), &expected_points);

        let mut closed_source = RawPath::new();
        closed_source.move_to(20.0, 21.0);
        closed_source.line_to(22.0, 23.0);
        closed_source.close();
        let mut open_destination = RawPath::new();
        open_destination.move_to(30.0, 31.0);
        open_destination.add_path(&closed_source, Mat2D::IDENTITY);
        open_destination.close();
        assert_eq!(
            &open_destination.verbs()[open_destination.verbs().len() - 2..],
            &[PathVerb::Close, PathVerb::Close]
        );
    }

    #[test]
    fn raw_path_swap_and_clear_operations_preserve_source_bookkeeping_rules() {
        let mut open = RawPath::new();
        open.move_to(1.0, 1.0);
        open.move_to(2.0, 2.0); // open, last move index 1
        let mut bulk = RawPath::from_verbs_and_points(
            vec![PathVerb::Move, PathVerb::Line],
            vec![Vec2D::new(10.0, 10.0), Vec2D::new(11.0, 11.0)],
        ); // closed, default last move index 0

        open.swap(&mut bulk);
        open.line_to(12.0, 12.0);
        bulk.line_to(3.0, 3.0);

        assert_eq!(
            open.verbs(),
            &[PathVerb::Move, PathVerb::Line, PathVerb::Line]
        );
        assert_eq!(
            bulk.verbs(),
            &[
                PathVerb::Move,
                PathVerb::Move,
                PathVerb::Move,
                PathVerb::Line,
            ]
        );
        assert_eq!(bulk.points()[2], Vec2D::new(1.0, 1.0));

        // Source rewind/reset close the contour but leave the saved move index.
        let refill = RawPath::from_verbs_and_points(
            vec![PathVerb::Move, PathVerb::Line],
            vec![Vec2D::new(20.0, 20.0), Vec2D::new(21.0, 21.0)],
        );
        open.rewind();
        open.add_path(&refill, Mat2D::IDENTITY);
        open.line_to(22.0, 22.0);
        assert_eq!(open.points()[2], Vec2D::new(21.0, 21.0));

        let mut reset_path = RawPath::new();
        reset_path.move_to(30.0, 30.0);
        reset_path.move_to(31.0, 31.0); // saved move index 1
        reset_path.reset();
        reset_path.add_path(&refill, Mat2D::IDENTITY);
        reset_path.line_to(23.0, 23.0);
        assert_eq!(reset_path.points()[2], Vec2D::new(21.0, 21.0));
    }

    #[test]
    fn transformed_path_appends_match_cpp_simd_evaluation_order() {
        let mut source = RawPath::new();
        source.move_to(85.5, -61.0);

        let mut transformed = RawPath::new();
        transformed.add_path(
            &source,
            Mat2D([0.8660254, 0.5, -0.5, 0.8660254, 12.124355, 7.0]),
        );

        assert_eq!(transformed.points()[0].x.to_bits(), 0x42e9_56cc);
        assert_eq!(transformed.points()[0].y.to_bits(), 0xc044_f68f);

        #[cfg(target_arch = "aarch64")]
        let zero_skew_matrix = std::hint::black_box(Mat2D([
            f32::from_bits(0x007f_ffff),
            f32::from_bits(0x8000_0000),
            f32::from_bits(0x8000_0000),
            f32::from_bits(0x007f_ffff),
            f32::from_bits(0x7fa0_1234),
            f32::from_bits(0x7f80_0000),
        ]));
        #[cfg(target_arch = "aarch64")]
        let mut exceptional = RawPath::new();
        #[cfg(target_arch = "aarch64")]
        exceptional.move_to(f32::from_bits(0x7f80_0000), f32::from_bits(0x8000_0000));
        #[cfg(target_arch = "aarch64")]
        let mut forward = RawPath::new();
        #[cfg(target_arch = "aarch64")]
        forward.add_path(&exceptional, zero_skew_matrix);
        #[cfg(target_arch = "aarch64")]
        assert!(forward.points()[0].x.is_nan());
        #[cfg(target_arch = "aarch64")]
        assert_eq!(forward.points()[0].y.to_bits(), 0x7f80_0000);

        #[cfg(target_arch = "aarch64")]
        let mut backwards = RawPath::new();
        #[cfg(target_arch = "aarch64")]
        backwards.add_path_backwards(&exceptional, zero_skew_matrix);
        #[cfg(target_arch = "aarch64")]
        assert!(backwards.points()[0].x.is_nan());
        #[cfg(target_arch = "aarch64")]
        assert_eq!(backwards.points()[0].y.to_bits(), 0x7f80_0000);
    }

    fn assert_backwards_round_trip(path: &RawPath) {
        let mut backwards = RawPath::new();
        backwards.add_path_backwards(path, Mat2D::IDENTITY);

        let mut restored = RawPath::new();
        restored.add_path_backwards(&backwards, Mat2D::IDENTITY);

        assert_eq!(&restored, path);
    }

    #[test]
    fn raw_path_mutators_normalize_contours_for_backwards_reversal() {
        let mut leading_line = RawPath::new();
        leading_line.line_to(1.0, 2.0);
        assert_eq!(leading_line.verbs(), &[PathVerb::Move, PathVerb::Line]);
        assert_eq!(
            leading_line.points(),
            &[Vec2D::new(0.0, 0.0), Vec2D::new(1.0, 2.0)]
        );
        assert_backwards_round_trip(&leading_line);

        let mut leading_quad = RawPath::new();
        leading_quad.quad_to(1.0, 2.0, 3.0, 4.0);
        assert_eq!(leading_quad.verbs(), &[PathVerb::Move, PathVerb::Quad]);
        assert_backwards_round_trip(&leading_quad);

        let mut path = RawPath::new();
        path.cubic_to(1.0, 2.0, 3.0, 4.0, 5.0, 6.0);
        path.close();
        path.close();
        path.cubic_to(7.0, 8.0, 9.0, 10.0, 11.0, 12.0);
        assert_eq!(
            path.verbs(),
            &[
                PathVerb::Move,
                PathVerb::Cubic,
                PathVerb::Close,
                PathVerb::Move,
                PathVerb::Cubic,
            ]
        );
        assert_eq!(
            path.points(),
            &[
                Vec2D::new(0.0, 0.0),
                Vec2D::new(1.0, 2.0),
                Vec2D::new(3.0, 4.0),
                Vec2D::new(5.0, 6.0),
                Vec2D::new(0.0, 0.0),
                Vec2D::new(7.0, 8.0),
                Vec2D::new(9.0, 10.0),
                Vec2D::new(11.0, 12.0),
            ]
        );
        assert_backwards_round_trip(&path);
    }

    #[test]
    fn add_path_backwards_handles_empty_close_only_move_only_and_empty_contours() {
        let empty = RawPath::new();
        assert_backwards_round_trip(&empty);

        let mut close_only = RawPath::new();
        close_only.close();
        assert_eq!(close_only, empty);
        assert_backwards_round_trip(&close_only);

        let mut move_only = RawPath::new();
        move_only.move_to(1.0, 2.0);
        assert_backwards_round_trip(&move_only);

        let mut empty_contours = RawPath::new();
        empty_contours.move_to(1.0, 2.0);
        empty_contours.move_to(3.0, 4.0);
        let mut reversed = RawPath::new();
        reversed.add_path_backwards(&empty_contours, Mat2D::IDENTITY);
        assert_eq!(reversed.verbs(), &[PathVerb::Move, PathVerb::Move]);
        assert_eq!(
            reversed.points(),
            &[Vec2D::new(3.0, 4.0), Vec2D::new(1.0, 2.0)]
        );
        assert_backwards_round_trip(&empty_contours);
    }

    #[test]
    fn add_path_backwards_reverses_open_line_quad_and_cubic_segments() {
        let mut source = RawPath::new();
        source.move_to(1.0, 2.0);
        source.line_to(3.0, 4.0);
        source.quad_to(5.0, 6.0, 7.0, 8.0);
        source.cubic_to(9.0, 10.0, 11.0, 12.0, 13.0, 14.0);

        let mut reversed = RawPath::new();
        reversed.add_path_backwards(&source, Mat2D::IDENTITY);

        assert_eq!(
            reversed.verbs(),
            &[
                PathVerb::Move,
                PathVerb::Cubic,
                PathVerb::Quad,
                PathVerb::Line
            ]
        );
        assert_eq!(
            reversed.points(),
            &[
                Vec2D::new(13.0, 14.0),
                Vec2D::new(11.0, 12.0),
                Vec2D::new(9.0, 10.0),
                Vec2D::new(7.0, 8.0),
                Vec2D::new(5.0, 6.0),
                Vec2D::new(3.0, 4.0),
                Vec2D::new(1.0, 2.0),
            ]
        );
    }

    #[test]
    fn add_path_backwards_reverses_contour_order_and_preserves_closes() {
        let mut source = RawPath::new();
        source.move_to(0.0, 0.0);
        source.line_to(1.0, 0.0);
        source.quad_to(2.0, 0.0, 3.0, 0.0);
        source.close();
        source.move_to(10.0, 0.0);
        source.cubic_to(11.0, 0.0, 12.0, 0.0, 13.0, 0.0);
        source.move_to(20.0, 0.0);
        source.line_to(21.0, 0.0);
        source.close();

        let mut reversed = RawPath::new();
        reversed.add_path_backwards(&source, Mat2D::IDENTITY);

        assert_eq!(
            reversed.verbs(),
            &[
                PathVerb::Move,
                PathVerb::Line,
                PathVerb::Close,
                PathVerb::Move,
                PathVerb::Cubic,
                PathVerb::Move,
                PathVerb::Quad,
                PathVerb::Line,
                PathVerb::Close,
            ]
        );
        assert_eq!(
            reversed.points(),
            &[
                Vec2D::new(21.0, 0.0),
                Vec2D::new(20.0, 0.0),
                Vec2D::new(13.0, 0.0),
                Vec2D::new(12.0, 0.0),
                Vec2D::new(11.0, 0.0),
                Vec2D::new(10.0, 0.0),
                Vec2D::new(3.0, 0.0),
                Vec2D::new(2.0, 0.0),
                Vec2D::new(1.0, 0.0),
                Vec2D::new(0.0, 0.0),
            ]
        );
    }

    #[test]
    fn add_path_backwards_transforms_only_the_appended_reversed_path() {
        let mut source = RawPath::new();
        source.move_to(1.0, 2.0);
        source.line_to(3.0, 4.0);

        let mut destination = RawPath::new();
        destination.move_to(-1.0, -2.0);
        destination.add_path_backwards(&source, Mat2D([2.0, 0.0, 0.0, 3.0, 5.0, 7.0]));

        assert_eq!(
            destination.verbs(),
            &[PathVerb::Move, PathVerb::Move, PathVerb::Line]
        );
        assert_eq!(
            destination.points(),
            &[
                Vec2D::new(-1.0, -2.0),
                Vec2D::new(11.0, 19.0),
                Vec2D::new(7.0, 13.0),
            ]
        );
    }

    #[test]
    fn add_path_backwards_prunes_segments_collapsed_by_transform() {
        let mut source = RawPath::new();
        source.move_to(1.0, 2.0);
        source.line_to(3.0, 4.0);

        let mut reversed = RawPath::new();
        reversed.add_path_backwards(&source, Mat2D([0.0, 0.0, 0.0, 0.0, 5.0, 7.0]));

        assert_eq!(reversed.verbs(), &[PathVerb::Move]);
        assert_eq!(reversed.points(), &[Vec2D::new(5.0, 7.0)]);
    }

    #[test]
    fn add_path_backwards_keeps_transformed_curves_with_distinct_controls() {
        let mut source = RawPath::new();
        source.move_to(0.0, 0.0);
        source.quad_to(1.0, 2.0, 0.0, 0.0);
        source.cubic_to(3.0, 4.0, 5.0, 6.0, 0.0, 0.0);

        let mut reversed = RawPath::new();
        reversed.add_path_backwards(&source, Mat2D([2.0, 0.0, 0.0, 3.0, 5.0, 7.0]));

        assert_eq!(
            reversed.verbs(),
            &[PathVerb::Move, PathVerb::Cubic, PathVerb::Quad]
        );
        assert_eq!(
            reversed.points(),
            &[
                Vec2D::new(5.0, 7.0),
                Vec2D::new(15.0, 25.0),
                Vec2D::new(11.0, 19.0),
                Vec2D::new(5.0, 7.0),
                Vec2D::new(7.0, 13.0),
                Vec2D::new(5.0, 7.0),
            ]
        );
    }

    #[test]
    fn add_path_backwards_prunes_fully_collapsed_transformed_curves() {
        let mut source = RawPath::new();
        source.move_to(1.0, 2.0);
        source.quad_to(3.0, 4.0, 5.0, 6.0);
        source.cubic_to(7.0, 8.0, 9.0, 10.0, 11.0, 12.0);

        let mut reversed = RawPath::new();
        reversed.add_path_backwards(&source, Mat2D([0.0, 0.0, 0.0, 0.0, 5.0, 7.0]));

        assert_eq!(reversed.verbs(), &[PathVerb::Move]);
        assert_eq!(reversed.points(), &[Vec2D::new(5.0, 7.0)]);
    }

    #[test]
    fn recording_serializer_matches_cpp_smoke_stream() {
        let mut factory = RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let mut path = factory.make_empty_render_path();
        let mut paint = factory.make_render_paint();

        path.move_to(0.0, 0.0);
        path.line_to(10.0, 0.0);
        path.line_to(10.0, 10.0);
        path.close();
        paint.color(0xff336699);

        factory.source("smoke", "", "manual");
        factory.frame_size(64, 64);
        factory.add_sample(0.0);
        renderer.save();
        renderer.draw_path(path.as_ref(), paint.as_ref());
        renderer.restore();
        factory.add_frame();

        assert_eq!(
            factory.stream(),
            concat!(
                "rive-golden-stream-v1\n",
                "makeEmptyRenderPath {id=1,fillRule=0,path={verbs=[],points=[]}}\n",
                "makeRenderPaint {id=1,style=fill,color=0xff000000,thickness=1,join=0,cap=0,feather=0,blendMode=3,shader=0}\n",
                "source file=\"smoke\" artboard=\"\" scene=\"manual\"\n",
                "frameSize width=64 height=64\n",
                "sample seconds=0\n",
                "save\n",
                "drawPath path={id=1,fillRule=0,path={verbs=[move,line,line,close],points=[(0,0),(10,0),(10,10)]}} paint={id=1,style=fill,color=0xff336699,thickness=1,join=0,cap=0,feather=0,blendMode=3,shader=0}\n",
                "restore\n",
                "frame\n",
            )
        );
    }

    #[test]
    fn recording_path_self_append_uses_a_frozen_source_snapshot() {
        let mut source = RawPath::new();
        source.move_to(1.0, 2.0);
        source.line_to(3.0, 4.0);
        let transform = Mat2D([2.0, 0.5, -0.25, 3.0, 5.0, 6.0]);

        let mut factory = RecordingFactory::new();
        let mut path = factory.make_render_path(source.clone(), FillRule::NonZero);
        path.add_render_path_self(transform);

        let mut expected = source.clone();
        expected.add_path(&source, transform);
        assert_eq!(recording_path(path.as_ref()).raw_path, expected);
    }

    #[test]
    fn sriv_serializer_matches_cpp_smoke_stream() {
        let mut factory = SerializingFactory::new();
        let mut renderer = factory.make_renderer();
        let path = factory.make_empty_render_path();
        let mut paint = factory.make_render_paint();

        paint.color(0xff336699);
        factory.frame_size(64, 64);
        renderer.save();
        renderer.draw_path(path.as_ref(), paint.as_ref());
        renderer.restore();
        factory.add_frame();

        assert_eq!(
            &*factory.bytes(),
            &[
                b'S', b'R', b'I', b'V', 1, // header/version
                3, 0, // makeRenderPath 0
                5, 0, // makeRenderPaint 0
                21, 0, 0x99, 0xcd, 0xcd, 0xf9, 0x0f, // color
                29, 64, 64, // frameSize
                7,  // save
                10, 0, 0,  // drawPath
                8,  // restore
                28, // frame
            ]
        );
    }

    #[test]
    fn sriv_serializer_does_not_emit_constructor_fill_rule() {
        let mut factory = SerializingFactory::new();
        let mut raw_path = RawPath::new();
        raw_path.move_to(1.0, 2.0);

        let _path = factory.make_render_path(raw_path, FillRule::EvenOdd);

        assert_eq!(&factory.bytes()[5..8], &[3, 0, 16]);
    }

    #[test]
    fn p3g_factory_aabb_helper_builds_the_pinned_nonzero_rectangle_path() {
        let mut factory = RecordingFactory::new();

        let _path = factory.make_render_path_from_aabb(Aabb::new(-2.0, 3.0, 5.0, 11.0));

        assert_eq!(
            factory.stream(),
            concat!(
                "rive-golden-stream-v1\n",
                "makeRenderPath {id=1,fillRule=0,path={verbs=[move,line,line,line,close],points=[(-2,3),(5,3),(5,11),(-2,11)]}}\n",
            )
        );
    }

    #[test]
    fn p3g_factory_font_helper_validates_and_owns_the_encoded_font() {
        let mut factory = NullFactory::new();
        let mut bytes = include_bytes!("../../../fixtures/fonts/roboto-a.ttf").to_vec();
        let expected = bytes.clone();

        let font = factory.decode_font(&bytes).expect("valid font decodes");
        bytes.fill(0);

        assert_eq!(font.bytes(), expected);
        assert_eq!(factory.decode_font(b"not a font"), Err(FontDecodeError));
    }

    #[test]
    fn p3g_renderer_transform_helpers_emit_the_pinned_matrices() {
        let factory = RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let radians = 0.5_f32;

        renderer.translate(3.0, -4.0);
        renderer.scale(2.0, 5.0);
        renderer.rotate(radians);

        assert_eq!(
            factory.stream(),
            format!(
                concat!(
                    "rive-golden-stream-v1\n",
                    "transform matrix=[1,0,0,1,3,-4]\n",
                    "transform matrix=[2,0,0,5,0,0]\n",
                    "transform matrix={}\n",
                ),
                mat_to_string(Mat2D([
                    radians.cos(),
                    radians.sin(),
                    -radians.sin(),
                    radians.cos(),
                    0.0,
                    0.0,
                ])),
            )
        );
    }

    #[test]
    fn p3g_compute_alignment_matches_every_pinned_fit_case() {
        let frame = Aabb::new(10.0, 20.0, 210.0, 120.0);
        let content = Aabb::new(-5.0, -10.0, 45.0, 10.0);
        let alignment = Vec2D::new(0.0, 0.0);

        assert_eq!(
            [
                compute_alignment(Fit::Fill, alignment, frame, content, 0.5),
                compute_alignment(Fit::Contain, alignment, frame, content, 0.5),
                compute_alignment(Fit::Cover, alignment, frame, content, 0.5),
                compute_alignment(Fit::FitWidth, alignment, frame, content, 0.5),
                compute_alignment(Fit::FitHeight, alignment, frame, content, 0.5),
                compute_alignment(Fit::None, alignment, frame, content, 0.5),
                compute_alignment(Fit::ScaleDown, alignment, frame, content, 0.5),
                compute_alignment(Fit::Layout, alignment, frame, content, 0.5),
            ],
            [
                Mat2D([4.0, 0.0, 0.0, 5.0, 30.0, 70.0]),
                Mat2D([4.0, 0.0, 0.0, 4.0, 30.0, 70.0]),
                Mat2D([5.0, 0.0, 0.0, 5.0, 10.0, 70.0]),
                Mat2D([4.0, 0.0, 0.0, 4.0, 30.0, 70.0]),
                Mat2D([5.0, 0.0, 0.0, 5.0, 10.0, 70.0]),
                Mat2D([1.0, 0.0, 0.0, 1.0, 90.0, 70.0]),
                Mat2D([1.0, 0.0, 0.0, 1.0, 90.0, 70.0]),
                Mat2D([0.5, 0.0, 0.0, 0.5, 100.0, 70.0]),
            ]
        );
    }

    #[test]
    fn p3g_glyph_run_annotations_match_pinned_break_and_joiner_rules() {
        let text = "a b\nc\u{2028}d\u{200b}e\u{2060}f"
            .chars()
            .collect::<Vec<_>>();
        let text_indices = (0..text.len() as u32).collect::<Vec<_>>();

        let annotations = annotate_glyph_runs(&text, &[&text_indices])
            .expect("shaper-produced indices address the source text");

        assert_eq!(
            annotations,
            vec![GlyphRunAnnotations {
                breaks: vec![0, 1, 2, 3, 3, 3, 4, 5, 5, 5, 6, 7, 8, 11],
                joiners: vec![9],
            }]
        );
    }

    #[test]
    fn records_buffers_gradients_images_and_meshes() {
        let mut factory = RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let shader = factory.make_linear_gradient(
            0.0,
            0.5,
            10.0,
            20.0,
            &[0xff000000, 0xffffffff],
            &[0.0, 1.0],
        );
        let mut paint = factory.make_render_paint();
        paint.shader(Some(shader.as_ref()));
        let image = factory.decode_image(&[1, 2, 3]).expect("image decodes");
        let mut vertices = factory.make_render_buffer(
            RenderBufferType::Vertex,
            RenderBufferFlags::MappedOnceAtInitialization,
            4,
        );
        vertices.map_mut().copy_from_slice(&[1, 2, 3, 4]);
        vertices.unmap();

        renderer.draw_image(
            Some(image.as_ref()),
            ImageSampler {
                wrap_x: ImageWrap::Repeat,
                wrap_y: ImageWrap::Mirror,
                filter: ImageFilter::Nearest,
            },
            BlendMode::Multiply,
            0.5,
        );
        renderer.draw_image_mesh(
            Some(image.as_ref()),
            ImageSampler::LINEAR_CLAMP,
            Some(vertices.as_ref()),
            None,
            None,
            2,
            3,
            BlendMode::SrcOver,
            1.0,
        );

        let stream = factory.stream();
        assert!(stream.contains(
            "makeLinearGradient id=1 start=(0,0.5) end=(10,20) stops=[{color=0xff000000,stop=0},{color=0xffffffff,stop=1}]\n"
        ));
        assert!(stream.contains("makeRenderPaint {id=1,style=fill,color=0xff000000,thickness=1,join=0,cap=0,feather=0,blendMode=3,shader=0}\n"));
        assert!(stream.contains("decodeImage id=1 width=0 height=0 data=010203\n"));
        assert!(stream.contains("makeRenderBuffer id=1 type=1 flags=1 size=4\n"));
        assert!(stream.contains("bufferData id=1 type=1 size=4 data=01020304\n"));
        assert!(stream.contains(
            "drawImage image=1 sampler={wrapX=1,wrapY=2,filter=1,key=16} blendMode=24 opacity=0.5\n"
        ));
        assert!(stream.contains(
            "drawImageMesh image=1 sampler={wrapX=0,wrapY=0,filter=0,key=0} vertices=1 uvs=0 indices=0 vertexCount=2 indexCount=3 blendMode=3 opacity=1\n"
        ));
    }

    #[test]
    fn pure_rust_float_formatter_pins_cpp_defaultfloat_boundaries() {
        let cases = [
            (0x0000_0000, "0"),
            (0x8000_0000, "-0"),
            (0x3dcc_cccd, "0.100000001"),
            (0x0000_0001, "1.40129846e-45"),
            (0x007f_ffff, "1.17549421e-38"),
            (0x0080_0000, "1.17549435e-38"),
            (0x7f7f_ffff, "3.40282347e+38"),
            (0x38d1_b716, "9.99999902e-05"),
            (0x38d1_b717, "9.99999975e-05"),
            (0x38d1_b718, "0.000100000005"),
            (0x4e6e_6b27, "999999936"),
            (0x4e6e_6b28, "1e+09"),
            (0x4e6e_6b29, "1.00000006e+09"),
            (0x411f_ffff, "9.99999905"),
            (0x3d4c_cccd, "0.0500000007"),
            (0x43c0_2f80, "384.371094"),
            (0x7f80_0000, "inf"),
            (0xff80_0000, "-inf"),
            (0x7fc0_0000, "nan"),
            (0xffc0_0000, "nan"),
        ];
        for (bits, expected) in cases {
            assert_eq!(float_to_string(f32::from_bits(bits)), expected);
        }
    }

    #[test]
    fn pure_rust_float_formatter_matches_c_oracle_corpus_digest() {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        let mut count = 0_u64;
        for_float_formatter_corpus(|value| {
            let formatted = float_to_string(value);
            for byte in formatted.bytes().chain(std::iter::once(0xff)) {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
            }
            count += 1;
        });
        assert_eq!(count, 1_050_928);
        assert_eq!(hash, 0x3e76_805d_71c7_9904);
    }

    fn for_float_formatter_corpus(mut visit: impl FnMut(f32)) {
        let boundary_bits = [
            0x0000_0000,
            0x8000_0000,
            0x0000_0001,
            0x007f_ffff,
            0x0080_0000,
            0x3dcc_cccd,
            0x7f7f_ffff,
            0xff7f_ffff,
            0x7f80_0000,
            0xff80_0000,
            0x7fc0_0000,
            0xffc0_0000,
        ];
        for bits in boundary_bits {
            visit(f32::from_bits(bits));
        }

        for center in [
            1e-5_f32,
            1e-4_f32,
            0.1_f32,
            1.0_f32,
            9.999_999_f32,
            1e8_f32,
            1e9_f32,
            f32::MIN_POSITIVE,
            f32::MAX,
        ] {
            let center = center.to_bits();
            for distance in 0..=64 {
                let below = center.saturating_sub(distance);
                let above = center.saturating_add(distance);
                visit(f32::from_bits(below));
                visit(f32::from_bits(above));
                visit(f32::from_bits(below | 0x8000_0000));
                visit(f32::from_bits(above | 0x8000_0000));
            }
        }

        let mut bits = 0x243f_6a88_u32;
        for _ in 0..1_048_576 {
            bits ^= bits << 13;
            bits ^= bits >> 17;
            bits ^= bits << 5;
            visit(f32::from_bits(bits));
        }
    }
}

#[cfg(all(test, feature = "tools"))]
mod image_size_tools_tests {
    use super::*;

    #[test]
    fn retained_image_reveals_in_place_once_and_restores_saved_dimensions() {
        let image = NullRenderImage {
            size_state: Default::default(),
            identity: Rc::new(()),
            width: 100,
            height: 75,
        };
        let retained = image.retain_image();
        assert_eq!(image.image_identity(), retained.image_identity());
        image.hide_size();
        retained.hide_size();
        assert!(retained.size_hidden());
        assert_eq!((image.width(), retained.height()), (0, 0));
        let before = render_image_reveal_generation();
        retained.reveal_size();
        assert_eq!(render_image_reveal_generation(), before.wrapping_add(1));
        image.reveal_size();
        assert_eq!(render_image_reveal_generation(), before.wrapping_add(1));
        assert!(!image.size_hidden());
        assert_eq!((image.width(), retained.height()), (100, 75));

        // A getter-only foreign owner may change while hidden. Reveal restores
        // the saved dimensions, but subsequent changed raw values stay live.
        let state = RenderImageSizeState::default();
        assert_eq!(state.visible_width(100), 100);
        assert_eq!(state.visible_height(75), 75);
        state.hide_size(100, 75);
        assert_eq!(state.visible_width(200), 0);
        assert_eq!(state.visible_height(150), 0);
        state.reveal_size();
        assert_eq!(state.visible_width(200), 100);
        assert_eq!(state.visible_height(150), 75);
        assert_eq!(state.visible_width(300), 300);
        assert_eq!(state.visible_height(225), 225);
        state.hide_size(300, 225);
        state.reveal_size();
        assert_eq!(state.visible_width(300), 300);
        assert_eq!(state.visible_height(225), 225);
    }
}
