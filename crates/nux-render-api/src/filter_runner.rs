//! Built-in ORE GPU executor for CSS `filter:` and `backdrop-filter:`.
//!
//! Runs directly on the active [`OreContextHandle`] exposed by [`Factory::ore`]
//! across WebGPU, WebGL2, Apple Metal, and Android Vulkan SPIR-V using the
//! precompiled `shaders/css_filter.rstb` binary (zero per-experience WGSL
//! compilation). On headless/recording factories (`factory.ore().is_none()`),
//! returns `Ok(None)` cleanly.
//!
//! ## iOS Core Animation (`CAFilter`) Blur Pipeline
//! 1. **2x box/tent decimation pyramid (`fs_downsample`)**: halves working
//!    dimensions `k` times (`k = 0..=5`) based on device-pixel blur radius so
//!    the working-mip `sigma_eff` stays compact (`<= 4.2px`), cropping the
//!    region-of-interest directly on pass 0 and clamping every tap to `uv_bounds`.
//! 2. **Separable hardware-bilinear Gaussian (`fs_gaussian`)**: horizontal then
//!    vertical pass using up to 11 bilinear taps (`21` discrete texels) with
//!    optional fused `5x4` straight-alpha color matrix on the final vertical
//!    pass (zero extra GPU passes for vibrancy / brightness / contrast / saturate).
//! 3. **Single-pass color matrix (`fs_color_matrix`)**: used when `blur == 0`
//!    and color matrix `!= I`.
//! 4. **Drop-shadow composite (`fs_drop_shadow`)**: blurs alpha mask shifted by
//!    `(dx, dy)`, tints with shadow color, and composites sharp source over the
//!    shadow in one pass.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use nux_ore_metal::bind_group_layout::{bindingMapForEntries, makeBindGroupLayoutFromBindingMap};
use nux_ore_metal::context::{ContextApi, ShaderPrewarmPipelineHint};
use nux_ore_metal::gpu_resource::AnyResourceHandle;
use nux_ore_metal::ore_cmd::ore_deferred_render_pass::beginRecordedRenderPass;
use nux_ore_metal::types::{
    BlendState, ClearColor, ColorAttachment, ColorTargetState, ColorWriteMask, CullMode,
    DepthStencilAttachment, DepthStencilState, FaceWinding, Filter, LoadOp, PipelineDesc,
    PrimitiveTopology, RenderPassDesc, SampEntry, SamplerDesc, StoreOp, TexEntry, TextureAspect,
    TextureFormat, UBOEntry, WrapMode,
};

use crate::authored_ore_shader::{ExactGpuCanvasShaderOccurrence, profile_for_target};
use crate::model3d_runner::decode_builtin_verified_artifact;
use crate::scene3d_runner::resolve_prewarm_ore;
use crate::shader_hook_runner::{
    BucketedTargetDecision, CapacityReusePolicy, DeadCanvasCacheSweeper,
    MAX_CACHED_SHARED_CANVAS_VIEWS, OreResourceKey, RetainedTarget,
    SharedCanvasBindGroupRegistry, SharedCanvasViewCache, WeakRenderCanvas,
    apply_retained_target_decision_with_pool, can_cache_canvas_sample_views,
    can_cache_deferred_bg, deferred_token_live, ensure_ubo_pool, insert_cached_canvas_view,
    lookup_cached_canvas_view, make_ore_bind_group, make_render_target_texture_and_view,
    maybe_sweep_dead_canvas_bind_groups_for_frame, notify_pooled_canvas_evicted, ore_resource_key,
    plan_bucketed_target, recycle_retained_target, register_canvas_bg_sweeper,
    resolve_cached_canvas_color_view, sweep_dead_canvas_bind_groups,
    sweep_dead_canvas_bind_groups_if_evicted, wrap_canvas_for_sampling,
};
use crate::{
    ColorInt, DeferredFrameCommitToken, Factory, GpuCanvasShaderArtifact,
    GpuCanvasShaderEntrySelection, GpuCanvasShaderProfile, GpuCanvasShaderStage, OreContextHandle,
    RenderCanvasHandle, RenderCanvasPool, WeakOreContextHandle, stable_ore_weak, weak_ore_matches,
};

const FILTER_LABEL: &str = "nuxie.css_filter";
const FILTER_SHADER_ASSET_ID: u32 = u32::MAX - 2;
pub const FILTER_UBO_BYTE_SIZE: usize = 224;
/// Hard cap on blur radius in CSS points (`64pt`).
pub const MAX_FILTER_BLUR_RADIUS_PT: f32 = 64.0;
/// Maximum number of symmetric bilinear tap pairs packed into `FilterParams`.
pub const MAX_GAUSSIAN_TAP_PAIRS: usize = 5;
/// Maximum discrete Gaussian kernel half-radius (`2 * MAX_GAUSSIAN_TAP_PAIRS`).
const MAX_DISCRETE_HALF_RADIUS: usize = MAX_GAUSSIAN_TAP_PAIRS * 2;
/// Maximum working-mip sigma before advancing one 2x decimation level.
const MAX_WORKING_SIGMA_PX: f32 = 4.2;
/// Maximum decimation pyramid levels (`1/2 .. 1/128`), keeping working `sigma_eff <= 4.2`
/// even for `64pt` blur at `8x` DPI (`512px`).
const MAX_DECIMATION_LEVELS: u32 = 7;

const BUILTIN_CSS_FILTER_RSTB_DEFLATE: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/css_filter.rstb.deflate"));

/// Embedded, unsigned-enveloped 4-backend RSTB v4 shader artifact for CSS filters.
pub fn builtin_css_filter_rstb() -> &'static [u8] {
    static BYTES: std::sync::OnceLock<Box<[u8]>> = std::sync::OnceLock::new();
    BYTES
        .get_or_init(|| {
            miniz_oxide::inflate::decompress_to_vec(BUILTIN_CSS_FILTER_RSTB_DEFLATE)
                .map(Vec::into_boxed_slice)
                .unwrap_or_default()
        })
        .as_ref()
}

/// SHA-256 of the full 4-backend `shaders/css_filter.rstb` binary.
const BUILTIN_CSS_FILTER_FULL_SHA256: [u8; 32] = [
    0x57, 0x06, 0xd5, 0x04, 0xbb, 0xd4, 0xf1, 0x1d, 0x9b, 0xf8, 0xc7, 0x82, 0x96, 0xf6, 0x38, 0xec,
    0x47, 0x7d, 0xf8, 0x11, 0x12, 0x9d, 0x12, 0x10, 0x4f, 0x6f, 0x8a, 0xd7, 0x1e, 0xc8, 0xb7, 0xab,
];
#[cfg(any(
    test,
    all(
        not(feature = "builtin-shaders-all"),
        target_arch = "wasm32",
        any(
            all(feature = "builtin-shaders-wgsl", feature = "builtin-shaders-glsl"),
            all(
                not(feature = "builtin-shaders-wgsl"),
                not(feature = "builtin-shaders-glsl")
            )
        )
    )
))]
const BUILTIN_CSS_FILTER_WEB_SHA256: [u8; 32] = [
    0x35, 0x22, 0x27, 0xe2, 0x73, 0x80, 0x29, 0x1e, 0x45, 0xcb, 0x09, 0xc1, 0x98, 0x72, 0x0b, 0x2a,
    0xf6, 0xab, 0xf6, 0xda, 0x2c, 0x58, 0xa0, 0x79, 0x87, 0xa1, 0x2e, 0x2b, 0x4e, 0xa5, 0x40, 0x0d,
];
#[cfg(any(
    test,
    all(
        not(feature = "builtin-shaders-all"),
        target_arch = "wasm32",
        feature = "builtin-shaders-wgsl",
        not(feature = "builtin-shaders-glsl")
    )
))]
const BUILTIN_CSS_FILTER_WEB_WGSL_SHA256: [u8; 32] = [
    0x84, 0x69, 0xb3, 0x6c, 0xcb, 0xe8, 0x57, 0x55, 0x1b, 0xad, 0x99, 0x8d, 0x6b, 0x9e, 0x65, 0x91,
    0xc9, 0x14, 0x90, 0xca, 0xf0, 0x79, 0x23, 0x4b, 0xe3, 0x68, 0xc0, 0xcc, 0xe1, 0xe6, 0xef, 0x83,
];
#[cfg(any(
    test,
    all(
        not(feature = "builtin-shaders-all"),
        target_arch = "wasm32",
        feature = "builtin-shaders-glsl",
        not(feature = "builtin-shaders-wgsl")
    )
))]
const BUILTIN_CSS_FILTER_WEB_GLSL_SHA256: [u8; 32] = [
    0x0e, 0x65, 0x5e, 0x61, 0xb0, 0x90, 0xd5, 0xa6, 0xdd, 0xff, 0x0b, 0x59, 0x2f, 0xc4, 0xa4, 0x44,
    0x9b, 0xb1, 0x2e, 0x51, 0x7d, 0xc2, 0x5c, 0x24, 0x99, 0x24, 0xc8, 0x67, 0x89, 0xed, 0xa1, 0x63,
];
const BUILTIN_CSS_FILTER_APPLE_METAL_SHA256: [u8; 32] = [
    0x0d, 0x1d, 0x89, 0x71, 0x67, 0x9b, 0xd5, 0xbe, 0x02, 0x4f, 0x1f, 0x12, 0xd6, 0xa8, 0x6a, 0x8a,
    0x1f, 0x26, 0xfb, 0xc2, 0x68, 0x15, 0xb8, 0x66, 0x38, 0x96, 0x21, 0x85, 0xae, 0xb8, 0x43, 0x1a,
];
const BUILTIN_CSS_FILTER_ANDROID_VULKAN_SHA256: [u8; 32] = [
    0xbd, 0x1e, 0x76, 0x18, 0x15, 0x54, 0xdf, 0x27, 0x1b, 0xfa, 0xb5, 0x5d, 0x6c, 0xb8, 0xe0, 0xe6,
    0x17, 0x9a, 0xfc, 0x45, 0x33, 0x17, 0xcb, 0x5f, 0x14, 0x9e, 0x2c, 0x55, 0x19, 0xd0, 0x56, 0x56,
];

/// SHA-256 of the exact `builtin_css_filter_rstb()` binary embedded for the
/// current target and feature configuration (`All`, `Web`, `WebWgsl`, `WebGlsl`,
/// `AppleMetal`, or `AndroidVulkan` canonical slice).
#[cfg(any(
    feature = "builtin-shaders-all",
    all(
        not(target_arch = "wasm32"),
        any(
            feature = "builtin-shaders-wgsl",
            all(target_os = "ios", feature = "builtin-shaders-spirv"),
            all(not(target_os = "ios"), not(target_os = "android"))
        )
    )
))]
pub const BUILTIN_CSS_FILTER_SHA256: [u8; 32] = BUILTIN_CSS_FILTER_FULL_SHA256;

/// SHA-256 of the exact `builtin_css_filter_rstb()` binary embedded for the
/// current target and feature configuration (`WebWgsl` canonical slice).
#[cfg(all(
    not(feature = "builtin-shaders-all"),
    target_arch = "wasm32",
    feature = "builtin-shaders-wgsl",
    not(feature = "builtin-shaders-glsl")
))]
pub const BUILTIN_CSS_FILTER_SHA256: [u8; 32] = BUILTIN_CSS_FILTER_WEB_WGSL_SHA256;

/// SHA-256 of the exact `builtin_css_filter_rstb()` binary embedded for the
/// current target and feature configuration (`WebGlsl` canonical slice).
#[cfg(all(
    not(feature = "builtin-shaders-all"),
    target_arch = "wasm32",
    feature = "builtin-shaders-glsl",
    not(feature = "builtin-shaders-wgsl")
))]
pub const BUILTIN_CSS_FILTER_SHA256: [u8; 32] = BUILTIN_CSS_FILTER_WEB_GLSL_SHA256;

/// SHA-256 of the exact `builtin_css_filter_rstb()` binary embedded for the
/// current target and feature configuration (`Web` canonical slice).
#[cfg(all(
    not(feature = "builtin-shaders-all"),
    target_arch = "wasm32",
    any(
        all(feature = "builtin-shaders-wgsl", feature = "builtin-shaders-glsl"),
        all(
            not(feature = "builtin-shaders-wgsl"),
            not(feature = "builtin-shaders-glsl")
        )
    )
))]
pub const BUILTIN_CSS_FILTER_SHA256: [u8; 32] = BUILTIN_CSS_FILTER_WEB_SHA256;

/// SHA-256 of the exact `builtin_css_filter_rstb()` binary embedded for the
/// current target and feature configuration (`AppleMetal` canonical slice).
#[cfg(all(
    not(feature = "builtin-shaders-all"),
    not(feature = "builtin-shaders-wgsl"),
    not(feature = "builtin-shaders-spirv"),
    not(target_arch = "wasm32"),
    target_os = "ios"
))]
pub const BUILTIN_CSS_FILTER_SHA256: [u8; 32] = BUILTIN_CSS_FILTER_APPLE_METAL_SHA256;

/// SHA-256 of the exact `builtin_css_filter_rstb()` binary embedded for the
/// current target and feature configuration (`AndroidVulkan` canonical slice).
#[cfg(all(
    not(feature = "builtin-shaders-all"),
    not(feature = "builtin-shaders-wgsl"),
    not(target_arch = "wasm32"),
    target_os = "android"
))]
pub const BUILTIN_CSS_FILTER_SHA256: [u8; 32] = BUILTIN_CSS_FILTER_ANDROID_VULKAN_SHA256;

/// Row-major `5x4` CSS RGBA color matrix applied in straight-alpha space:
/// `out = clamp(M * [r, g, b, a] + offset, 0, 1)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorMatrix5x4 {
    pub r: [f32; 4],
    pub g: [f32; 4],
    pub b: [f32; 4],
    pub a: [f32; 4],
    pub offset: [f32; 4],
}

impl Default for ColorMatrix5x4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl ColorMatrix5x4 {
    pub const IDENTITY: Self = Self {
        r: [1.0, 0.0, 0.0, 0.0],
        g: [0.0, 1.0, 0.0, 0.0],
        b: [0.0, 0.0, 1.0, 0.0],
        a: [0.0, 0.0, 0.0, 1.0],
        offset: [0.0, 0.0, 0.0, 0.0],
    };

    /// Returns `true` when this matrix is indistinguishable from identity.
    pub fn is_identity(&self) -> bool {
        let eps = 1e-4;
        let eq = |a: [f32; 4], b: [f32; 4]| {
            (a[0] - b[0]).abs() <= eps
                && (a[1] - b[1]).abs() <= eps
                && (a[2] - b[2]).abs() <= eps
                && (a[3] - b[3]).abs() <= eps
        };
        eq(self.r, Self::IDENTITY.r)
            && eq(self.g, Self::IDENTITY.g)
            && eq(self.b, Self::IDENTITY.b)
            && eq(self.a, Self::IDENTITY.a)
            && eq(self.offset, Self::IDENTITY.offset)
    }

    /// Composes `self` applied AFTER `prev`: `result(x) = self(prev(x))`.
    pub fn then(prev: Self, next: Self) -> Self {
        let m_prev = [prev.r, prev.g, prev.b, prev.a];
        let m_next = [next.r, next.g, next.b, next.a];
        let mut rows = [[0.0f32; 4]; 4];
        let mut offset = [0.0f32; 4];
        for r in 0..4 {
            for c in 0..4 {
                rows[r][c] = m_next[r][0] * m_prev[0][c]
                    + m_next[r][1] * m_prev[1][c]
                    + m_next[r][2] * m_prev[2][c]
                    + m_next[r][3] * m_prev[3][c];
            }
            offset[r] = m_next[r][0] * prev.offset[0]
                + m_next[r][1] * prev.offset[1]
                + m_next[r][2] * prev.offset[2]
                + m_next[r][3] * prev.offset[3]
                + next.offset[r];
        }
        Self {
            r: rows[0],
            g: rows[1],
            b: rows[2],
            a: rows[3],
            offset,
        }
    }

    /// W3C Filter Effects Level 1 `brightness(amount)`.
    pub fn brightness(amount: f32) -> Self {
        let b = if amount.is_finite() {
            amount.max(0.0)
        } else {
            1.0
        };
        Self {
            r: [b, 0.0, 0.0, 0.0],
            g: [0.0, b, 0.0, 0.0],
            b: [0.0, 0.0, b, 0.0],
            a: [0.0, 0.0, 0.0, 1.0],
            offset: [0.0, 0.0, 0.0, 0.0],
        }
    }

    /// W3C Filter Effects Level 1 `contrast(amount)`.
    pub fn contrast(amount: f32) -> Self {
        let c = if amount.is_finite() {
            amount.max(0.0)
        } else {
            1.0
        };
        let t = 0.5 * (1.0 - c);
        Self {
            r: [c, 0.0, 0.0, 0.0],
            g: [0.0, c, 0.0, 0.0],
            b: [0.0, 0.0, c, 0.0],
            a: [0.0, 0.0, 0.0, 1.0],
            offset: [t, t, t, 0.0],
        }
    }

    /// W3C Filter Effects Level 1 `saturate(amount)` (Rec. 709 luminance).
    pub fn saturate(amount: f32) -> Self {
        let s = if amount.is_finite() {
            amount.max(0.0)
        } else {
            1.0
        };
        let inv = 1.0 - s;
        const LR: f32 = 0.2126;
        const LG: f32 = 0.7152;
        const LB: f32 = 0.0722;
        Self {
            r: [LR * inv + s, LG * inv, LB * inv, 0.0],
            g: [LR * inv, LG * inv + s, LB * inv, 0.0],
            b: [LR * inv, LG * inv, LB * inv + s, 0.0],
            a: [0.0, 0.0, 0.0, 1.0],
            offset: [0.0, 0.0, 0.0, 0.0],
        }
    }

    /// W3C Filter Effects Level 1 `grayscale(amount)` (`0..=1`).
    pub fn grayscale(amount: f32) -> Self {
        let g = if amount.is_finite() {
            amount.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self::saturate(1.0 - g)
    }

    /// W3C Filter Effects Level 1 `hue-rotate(degrees)`.
    pub fn hue_rotate(degrees: f32) -> Self {
        let deg = if degrees.is_finite() { degrees } else { 0.0 };
        let rad = deg.to_radians();
        let c = rad.cos();
        let s = rad.sin();
        Self {
            r: [
                0.213 + c * 0.787 - s * 0.213,
                0.715 - c * 0.715 - s * 0.715,
                0.072 - c * 0.072 + s * 0.928,
                0.0,
            ],
            g: [
                0.213 - c * 0.213 + s * 0.143,
                0.715 + c * 0.285 + s * 0.140,
                0.072 - c * 0.072 - s * 0.283,
                0.0,
            ],
            b: [
                0.213 - c * 0.213 - s * 0.787,
                0.715 - c * 0.715 + s * 0.715,
                0.072 + c * 0.928 + s * 0.072,
                0.0,
            ],
            a: [0.0, 0.0, 0.0, 1.0],
            offset: [0.0, 0.0, 0.0, 0.0],
        }
    }

    /// W3C Filter Effects Level 1 `sepia(amount)` (`0..=1`).
    pub fn sepia(amount: f32) -> Self {
        let s = if amount.is_finite() {
            amount.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let inv = 1.0 - s;
        Self {
            r: [0.393 * s + inv, 0.769 * s, 0.189 * s, 0.0],
            g: [0.349 * s, 0.686 * s + inv, 0.168 * s, 0.0],
            b: [0.272 * s, 0.534 * s, 0.131 * s + inv, 0.0],
            a: [0.0, 0.0, 0.0, 1.0],
            offset: [0.0, 0.0, 0.0, 0.0],
        }
    }

    /// W3C Filter Effects Level 1 `invert(amount)` (`0..=1`).
    pub fn invert(amount: f32) -> Self {
        let i = if amount.is_finite() {
            amount.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let scale = 1.0 - 2.0 * i;
        Self {
            r: [scale, 0.0, 0.0, 0.0],
            g: [0.0, scale, 0.0, 0.0],
            b: [0.0, 0.0, scale, 0.0],
            a: [0.0, 0.0, 0.0, 1.0],
            offset: [i, i, i, 0.0],
        }
    }
}

/// Drop-shadow filter specification in device pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DropShadowSpec {
    pub offset_x_px: f32,
    pub offset_y_px: f32,
    pub blur_px: f32,
    /// ARGB color (`0xAARRGGBB`); alpha `0` disables drop-shadow.
    pub color: ColorInt,
}

impl DropShadowSpec {
    #[inline]
    pub fn is_active(&self) -> bool {
        (self.color >> 24) & 0xFF != 0
    }
}

/// Complete element `filter:` pass specification.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CssFilterSpec {
    /// Device-pixel Gaussian blur sigma (`blur_pt * dpi`, clamped to `0..=64*dpi`).
    pub blur_px: f32,
    /// Combined `5x4` CSS color matrix (`brightness`, `contrast`, `saturate`,
    /// `grayscale`, `hue-rotate`, `sepia`, `invert`).
    pub color_matrix: ColorMatrix5x4,
    /// Optional alpha-mask drop-shadow.
    pub drop_shadow: Option<DropShadowSpec>,
    /// Minimum decimation depth (`0` for element filters; may be higher on constrained targets).
    pub min_decimation_k: u32,
}

impl CssFilterSpec {
    /// Returns `true` when any filter operation produces a visible change.
    pub fn is_active(&self) -> bool {
        (self.blur_px.is_finite() && self.blur_px > 0.01)
            || !self.color_matrix.is_identity()
            || self.drop_shadow.is_some_and(|s| s.is_active())
    }
}

/// Complete `backdrop-filter:` pass specification over a source ROI.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BackdropFilterSpec {
    /// Device-pixel Gaussian blur sigma (`backdrop_blur_pt * dpi`).
    pub blur_px: f32,
    /// Combined `5x4` vibrancy/color matrix (`saturate`, `brightness`, `contrast`).
    pub color_matrix: ColorMatrix5x4,
    /// Normalized source ROI `(u0, v0, du, dv)` inside `source_canvas`.
    pub roi_uv: [f32; 4],
    /// Minimum decimation depth (`0` default; `2` for Android Vulkan `1/4`-res ROI guardrail).
    pub min_decimation_k: u32,
}

impl Default for BackdropFilterSpec {
    fn default() -> Self {
        Self {
            blur_px: 0.0,
            color_matrix: ColorMatrix5x4::IDENTITY,
            roi_uv: [0.0, 0.0, 1.0, 1.0],
            min_decimation_k: 0,
        }
    }
}

impl BackdropFilterSpec {
    pub fn is_active(&self) -> bool {
        (self.blur_px.is_finite() && self.blur_px > 0.01) || !self.color_matrix.is_identity()
    }
}

/// Hardware-bilinear separable Gaussian tap schedule packed for `FilterParams`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GaussianTapSchedule {
    pub decimation_k: u32,
    pub sigma_eff: f32,
    pub pair_count: usize,
    pub center_weight: f32,
    pub pair_weights: [f32; MAX_GAUSSIAN_TAP_PAIRS],
    pub pair_offsets: [f32; MAX_GAUSSIAN_TAP_PAIRS],
}

/// Computes the iOS Core Animation-style power-of-2 decimation depth `k` and
/// hardware-bilinear Gaussian tap weights/offsets for device-pixel sigma `blur_px`.
pub fn plan_gaussian_schedule(blur_px: f32, min_decimation_k: u32) -> GaussianTapSchedule {
    let r_px = if blur_px.is_finite() {
        blur_px.max(0.0)
    } else {
        0.0
    };
    let mut k = min_decimation_k.min(MAX_DECIMATION_LEVELS);
    while k < MAX_DECIMATION_LEVELS && (r_px / (1u32 << k) as f32) > MAX_WORKING_SIGMA_PX {
        k += 1;
    }
    let scale = (1u32 << k) as f32;
    let sigma_eff = (r_px / scale).max(0.25);

    // Discrete symmetric Gaussian kernel g(0..=10).
    let mut g = [0.0f32; MAX_DISCRETE_HALF_RADIUS + 1];
    let inv_two_var = 0.5 / (sigma_eff * sigma_eff);
    let mut total = 1.0f32;
    g[0] = 1.0;
    for (i, slot) in g.iter_mut().enumerate().skip(1) {
        let fi = i as f32;
        let w = (-fi * fi * inv_two_var).exp();
        *slot = w;
        total += 2.0 * w;
    }
    let inv_total = if total > 0.0 { 1.0 / total } else { 1.0 };
    for w in &mut g {
        *w *= inv_total;
    }

    // Fold adjacent discrete taps (2j-1, 2j) into hardware-bilinear taps.
    let mut pair_weights = [0.0f32; MAX_GAUSSIAN_TAP_PAIRS];
    let mut pair_offsets = [0.0f32; MAX_GAUSSIAN_TAP_PAIRS];
    let mut pair_count = 0usize;
    let mut kept_sum = g[0];
    for j in 0..MAX_GAUSSIAN_TAP_PAIRS {
        let i1 = j * 2 + 1;
        let i2 = j * 2 + 2;
        let w1 = g[i1];
        let w2 = g[i2];
        let wp = w1 + w2;
        if wp < 1e-4 {
            break;
        }
        pair_weights[pair_count] = wp;
        pair_offsets[pair_count] = (i1 as f32 * w1 + i2 as f32 * w2) / wp;
        kept_sum += 2.0 * wp;
        pair_count += 1;
    }

    // Renormalize retained taps so total energy equals exact 1.0.
    let renorm = if kept_sum > 0.0 { 1.0 / kept_sum } else { 1.0 };
    let center_weight = g[0] * renorm;
    for w in pair_weights.iter_mut().take(pair_count) {
        *w *= renorm;
    }

    GaussianTapSchedule {
        decimation_k: k,
        sigma_eff,
        pair_count,
        center_weight,
        pair_weights,
        pair_offsets,
    }
}

/// Decodes `builtin_css_filter_rstb()` (or a caller-provided slice). Native
/// Metal/Vulkan provenance is granted ONLY when `rstb_bytes` matches the exact
/// `BUILTIN_CSS_FILTER_SHA256` digest.
pub fn decode_builtin_filter_artifact(
    rstb_bytes: &[u8],
    profile: GpuCanvasShaderProfile,
) -> Result<GpuCanvasShaderArtifact, String> {
    decode_builtin_verified_artifact(
        FILTER_SHADER_ASSET_ID,
        rstb_bytes,
        &[
            BUILTIN_CSS_FILTER_FULL_SHA256,
            BUILTIN_CSS_FILTER_APPLE_METAL_SHA256,
            BUILTIN_CSS_FILTER_ANDROID_VULKAN_SHA256,
        ],
        profile,
    )
}

#[derive(Clone, Copy)]
struct FilterUniformData {
    uv_rect: [f32; 4],
    uv_bounds: [f32; 4],
    pass_info: [f32; 4],
    tap_weights_a: [f32; 4],
    tap_weights_b: [f32; 4],
    tap_offsets_a: [f32; 4],
    tap_offsets_b: [f32; 4],
    cm: ColorMatrix5x4,
    shadow_color: [f32; 4],
    shadow_params: [f32; 4],
}

impl FilterUniformData {
    fn to_bytes(&self) -> [u8; FILTER_UBO_BYTE_SIZE] {
        let vecs: [[f32; 4]; 14] = [
            self.uv_rect,
            self.uv_bounds,
            self.pass_info,
            self.tap_weights_a,
            self.tap_weights_b,
            self.tap_offsets_a,
            self.tap_offsets_b,
            self.cm.r,
            self.cm.g,
            self.cm.b,
            self.cm.a,
            self.cm.offset,
            self.shadow_color,
            self.shadow_params,
        ];
        let mut out = [0u8; FILTER_UBO_BYTE_SIZE];
        let mut off = 0usize;
        for v in &vecs {
            for f in v {
                out[off..off + 4].copy_from_slice(&f.to_ne_bytes());
                off += 4;
            }
        }
        out
    }
}

/// Output of a CSS `filter:` or `backdrop-filter:` ORE pass.
///
/// When bucketed capacity reuse is active, `canvas` may have backing dimensions
/// larger than `(active_width, active_height)`. Callers MUST composite strictly
/// the top-left `[0..active_width, 0..active_height]` sub-rectangle so spare
/// capacity never stretches or bleeds.
#[derive(Clone)]
pub struct FilterPassOutput {
    pub canvas: RenderCanvasHandle,
    pub active_width: u32,
    pub active_height: u32,
}

const MAX_CACHED_FILTER_BGS: usize = 24;

/// Number of unused frames before an idle shared CSS-filter scratch texture is
/// evicted (matching `OffscreenTargetPool::IDLE_EVICT_FRAMES`).
pub const FILTER_SCRATCH_IDLE_EVICT_FRAMES: u64 = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CachedFilterBgKey {
    layout: OreResourceKey,
    ubo: OreResourceKey,
    src_view: OreResourceKey,
    aux_view: Option<OreResourceKey>,
    sampler: OreResourceKey,
}

struct CachedFilterBgEntry {
    key: CachedFilterBgKey,
    // Consumer-before-producer drop order: bind group -> wrapped canvas views -> weak refs.
    bind_group: AnyResourceHandle,
    _wrapped_views: [Option<AnyResourceHandle>; 2],
    canvas_weaks: [Option<WeakRenderCanvas>; 2],
    scratch_weaks: [Option<Weak<()>>; 2],
    commit_token: Option<Arc<DeferredFrameCommitToken>>,
}

impl CachedFilterBgEntry {
    #[inline]
    fn canvas_weaks_alive(&self) -> bool {
        self.canvas_weaks
            .iter()
            .flatten()
            .all(|w| w.strong_count() > 0)
    }

    #[inline]
    fn scratch_weaks_alive(&self) -> bool {
        self.scratch_weaks
            .iter()
            .flatten()
            .all(|w| w.strong_count() > 0)
    }

    #[inline]
    fn all_weaks_alive(&self) -> bool {
        self.canvas_weaks_alive() && self.scratch_weaks_alive()
    }

    #[inline]
    fn has_any_weak(&self) -> bool {
        self.canvas_weaks.iter().any(Option::is_some)
            || self.scratch_weaks.iter().any(Option::is_some)
    }
}

#[derive(Clone)]
struct FilterTexInput {
    view: AnyResourceHandle,
    canvas_weak: Option<WeakRenderCanvas>,
    scratch_weak: Option<Weak<()>>,
}

impl FilterTexInput {
    #[inline]
    fn scratch(view: AnyResourceHandle, liveness: Weak<()>) -> Self {
        Self {
            view,
            canvas_weak: None,
            scratch_weak: Some(liveness),
        }
    }
}

#[derive(Clone, Copy)]
struct FilterBgCacheCtx<'a> {
    is_recording: bool,
    can_cache_bg: bool,
    can_cache_canvas_views: bool,
    commit_token: Option<&'a Arc<DeferredFrameCommitToken>>,
}

struct ScratchTex {
    // Liveness sentinel dropped BEFORE sweeping dependent BindGroups and
    // dropping `view` / `_texture` (guarantees BG -> View -> Texture drop order).
    liveness: Rc<()>,
    // Consumer-before-producer drop order: view drops before underlying texture.
    view: AnyResourceHandle,
    _texture: AnyResourceHandle,
    width: u32,
    height: u32,
    active_width: u32,
    active_height: u32,
    /// Prior frame's high-water active dimensions across all siblings that used
    /// this shared scratch slot, kept distinct from `active_width`/`active_height`
    /// (which reflect the most recent sibling pass) so `begin_frame` compares
    /// consecutive frame maxima when advancing or resetting `shrink_streak`.
    prev_frame_max_w: u32,
    prev_frame_max_h: u32,
    shrink_streak: u16,
    frame_max_w: u32,
    frame_max_h: u32,
    used_this_frame: bool,
    created_frame: u64,
    last_used_frame: u64,
    commit_token: Option<Arc<DeferredFrameCommitToken>>,
}

fn retire_scratch_entries(ore: Option<&OreContextHandle>, retired: Vec<ScratchTex>) {
    if retired.is_empty() {
        return;
    }
    let mut gpu_handles: Vec<(AnyResourceHandle, AnyResourceHandle)> =
        Vec::with_capacity(retired.len());
    for s in retired {
        drop(s.liveness);
        gpu_handles.push((s.view, s._texture));
    }
    notify_pooled_canvas_evicted();
    if let Some(ore) = ore {
        sweep_dead_canvas_bind_groups(ore);
    }
    // Tuple drops `.0` (`view`) before `.1` (`_texture`).
    drop(gpu_handles);
}

/// Returns `true` when growing an existing `(pw, ph)` scratch texture to cover
/// `(rw, rh)` via axis-wise max `(max(pw, rw), max(ph, rh))` stays bounded in
/// area (avoiding e.g. `3000x32` + `32x3000` exploding into a 36 MB `3000x3000`
/// texture when two separate aspect-specific scratch textures total only 768 KB).
#[inline]
fn is_union_aspect_compatible(pw: u32, ph: u32, rw: u32, rh: u32) -> bool {
    let uw = pw.max(rw);
    let uh = ph.max(rh);
    let union_bytes = rgba_bytes(uw, uh);
    let prev_bytes = rgba_bytes(pw, ph);
    let req_bytes = rgba_bytes(rw, rh);
    let combined_bytes = prev_bytes.saturating_add(req_bytes);
    let excess_bytes = union_bytes.saturating_sub(prev_bytes.max(req_bytes));
    union_bytes <= combined_bytes.saturating_mul(2)
        || excess_bytes < CapacityReusePolicy::FILTER_TARGET.fast_shrink_min_excess_bytes
}

/// Two-lane shared scratch slot (`primary` + optional `alt` for opposing aspect
/// ratios like wide banner `3000x32` vs tall strip `32x3000`). Normal compatible
/// siblings share `primary` exclusively (`alt` stays `None`).
#[derive(Default)]
struct ScratchSlot {
    primary: Option<ScratchTex>,
    alt: Option<ScratchTex>,
    /// Lane (`0 = primary`, `1 = alt`) chosen for the active filter invocation.
    active_lane: u8,
}

impl ScratchSlot {
    #[inline]
    fn is_empty(&self) -> bool {
        self.primary.is_none() && self.alt.is_none()
    }

    #[inline]
    fn has_any(&self) -> bool {
        self.primary.is_some() || self.alt.is_some()
    }

    #[inline]
    fn retained_bytes(&self) -> u64 {
        let a = self
            .primary
            .as_ref()
            .map_or(0, |s| rgba_bytes(s.width, s.height));
        let b = self
            .alt
            .as_ref()
            .map_or(0, |s| rgba_bytes(s.width, s.height));
        a.saturating_add(b)
    }

    #[inline]
    fn lane(&self, lane: u8) -> Option<&ScratchTex> {
        if lane == 0 {
            self.primary.as_ref()
        } else {
            self.alt.as_ref()
        }
    }

    #[inline]
    fn lane_mut(&mut self, lane: u8) -> &mut Option<ScratchTex> {
        if lane == 0 {
            &mut self.primary
        } else {
            &mut self.alt
        }
    }

    #[inline]
    fn active(&self) -> Option<&ScratchTex> {
        self.lane(self.active_lane)
    }

    /// Selects lane `0` (`primary`) or `1` (`alt`) for a `(req_w, req_h)` pass:
    /// prefers the smallest covering lane, otherwise grows `primary` when union
    /// aspect is compatible, or routes opposing-aspect siblings to `alt`.
    fn choose_lane(&self, req_w: u32, req_h: u32) -> u8 {
        let rw = req_w.max(1);
        let rh = req_h.max(1);
        let p_covers = self
            .primary
            .as_ref()
            .is_some_and(|s| s.width >= rw && s.height >= rh);
        let a_covers = self
            .alt
            .as_ref()
            .is_some_and(|s| s.width >= rw && s.height >= rh);
        match (p_covers, a_covers) {
            (true, true) => {
                let pb = self
                    .primary
                    .as_ref()
                    .map_or(u64::MAX, |s| rgba_bytes(s.width, s.height));
                let ab = self
                    .alt
                    .as_ref()
                    .map_or(u64::MAX, |s| rgba_bytes(s.width, s.height));
                if ab < pb { 1 } else { 0 }
            }
            (true, false) => 0,
            (false, true) => 1,
            (false, false) => match &self.primary {
                None => 0,
                Some(p) if is_union_aspect_compatible(p.width, p.height, rw, rh) => 0,
                Some(_) => 1,
            },
        }
    }

    fn drain_into(&mut self, retired: &mut Vec<ScratchTex>) {
        if let Some(s) = self.primary.take() {
            retired.push(s);
        }
        if let Some(s) = self.alt.take() {
            retired.push(s);
        }
        self.active_lane = 0;
    }

    fn normalize(&mut self) {
        if self.primary.is_none() && self.alt.is_some() {
            self.primary = self.alt.take();
            if self.active_lane == 1 {
                self.active_lane = 0;
            }
        }
    }
}

/// Shared pool of intermediate CSS-filter ORE scratch textures
/// (`downsample_chain`, `ping_a`, `ping_b`, `shadow_tmp`) owned by
/// [`FilterGpuCache`] and reused across every `BoxFilter` in the scene.
///
/// Because ORE render passes execute strictly sequentially in command-stream
/// order and every pass clears its target with `LoadOp::clear` and clamps
/// sampling to `[0..active_w, 0..active_h]`, all filters in a frame safely
/// share one scratch pyramid instead of retaining per-node scratch textures.
#[derive(Default)]
struct FilterScratchPool {
    ore: Option<WeakOreContextHandle>,
    ore_format: Option<TextureFormat>,
    downsample_chain: Vec<ScratchSlot>,
    ping_a: ScratchSlot,
    ping_b: ScratchSlot,
    shadow_tmp: ScratchSlot,
    frame_counter: u64,
    managed_frames: bool,
}

impl FilterScratchPool {
    fn has_scratch(&self) -> bool {
        self.downsample_chain.iter().any(ScratchSlot::has_any)
            || self.ping_a.has_any()
            || self.ping_b.has_any()
            || self.shadow_tmp.has_any()
    }

    fn retained_bytes(&self) -> u64 {
        let mut total = 0u64;
        for slot in &self.downsample_chain {
            total = total.saturating_add(slot.retained_bytes());
        }
        total = total.saturating_add(self.ping_a.retained_bytes());
        total = total.saturating_add(self.ping_b.retained_bytes());
        total = total.saturating_add(self.shadow_tmp.retained_bytes());
        total
    }

    fn drain_all_into(&mut self, retired: &mut Vec<ScratchTex>) {
        for mut slot in self.downsample_chain.drain(..) {
            slot.drain_into(retired);
        }
        self.ping_a.drain_into(retired);
        self.ping_b.drain_into(retired);
        self.shadow_tmp.drain_into(retired);
    }

    fn release_all(&mut self, ore: Option<&OreContextHandle>) {
        let mut retired = Vec::new();
        self.drain_all_into(&mut retired);
        retire_scratch_entries(ore, retired);
    }

    fn clear(&mut self, ore: Option<&OreContextHandle>) {
        self.release_all(ore);
        self.ore = None;
        self.ore_format = None;
    }

    fn ensure_ore(&mut self, ore: &OreContextHandle, format: TextureFormat) {
        let matches = self
            .ore
            .as_ref()
            .is_some_and(|w| weak_ore_matches(w, ore))
            && self.ore_format == Some(format);
        if !matches {
            let old_ore = self.ore.as_ref().and_then(Weak::upgrade);
            self.release_all(old_ore.as_ref());
            self.ore = Some(stable_ore_weak(ore));
            self.ore_format = Some(format);
        }
    }

    fn prune_abandoned(
        &mut self,
        is_recording: bool,
        effective_token: Option<&Arc<DeferredFrameCommitToken>>,
        ore: &OreContextHandle,
    ) {
        if !is_recording {
            return;
        }
        let mut retired = Vec::new();
        let prune_tex = |tex: &mut Option<ScratchTex>, retired: &mut Vec<ScratchTex>| {
            if tex.as_ref().is_some_and(|s| {
                s.commit_token
                    .as_ref()
                    .is_some_and(|tok| !deferred_token_live(Some(tok), effective_token))
            }) && let Some(old) = tex.take()
            {
                retired.push(old);
            }
        };
        let prune_slot = |slot: &mut ScratchSlot, retired: &mut Vec<ScratchTex>| {
            prune_tex(&mut slot.primary, retired);
            prune_tex(&mut slot.alt, retired);
            slot.normalize();
        };
        for slot in &mut self.downsample_chain {
            prune_slot(slot, &mut retired);
        }
        prune_slot(&mut self.ping_a, &mut retired);
        prune_slot(&mut self.ping_b, &mut retired);
        prune_slot(&mut self.shadow_tmp, &mut retired);
        while self.downsample_chain.last().is_some_and(ScratchSlot::is_empty) {
            self.downsample_chain.pop();
        }
        retire_scratch_entries(Some(ore), retired);
    }

    fn begin_frame(&mut self, ore: Option<&OreContextHandle>) {
        self.managed_frames = true;
        self.frame_counter = self.frame_counter.saturating_add(1);
        let now = self.frame_counter;
        let mut retired = Vec::new();
        let step_tex = |tex: &mut Option<ScratchTex>, retired: &mut Vec<ScratchTex>| {
            let mut drop_slot = false;
            if let Some(s) = tex.as_mut() {
                if s.used_this_frame {
                    let max_w = s.frame_max_w.max(1);
                    let max_h = s.frame_max_h.max(1);
                    let excess_bytes =
                        rgba_bytes(s.width, s.height).saturating_sub(rgba_bytes(max_w, max_h));
                    let dec = plan_bucketed_target(
                        Some((
                            s.width,
                            s.height,
                            s.prev_frame_max_w,
                            s.prev_frame_max_h,
                            s.shrink_streak,
                        )),
                        max_w,
                        max_h,
                        s.width.max(max_w),
                        crate::shader_hook_runner::MAX_SHADER_AGGREGATE_TARGET_BYTES,
                        Some(CapacityReusePolicy::FILTER_TARGET),
                    );
                    match dec {
                        BucketedTargetDecision::Reuse { new_shrink_streak } => {
                            s.active_width = max_w;
                            s.active_height = max_h;
                            s.prev_frame_max_w = max_w;
                            s.prev_frame_max_h = max_h;
                            s.shrink_streak = new_shrink_streak;
                        }
                        BucketedTargetDecision::Allocate { .. } => {
                            // Only shrink shared scratch when excess VRAM is meaningful
                            // (>= 256 KiB); otherwise keep the warm texture to avoid
                            // rebuilding every filter's cached BindGroups for a few KiB.
                            if excess_bytes
                                >= CapacityReusePolicy::FILTER_TARGET.fast_shrink_min_excess_bytes
                            {
                                drop_slot = true;
                            } else {
                                s.active_width = max_w;
                                s.active_height = max_h;
                                s.prev_frame_max_w = max_w;
                                s.prev_frame_max_h = max_h;
                                s.shrink_streak = 0;
                            }
                        }
                    }
                    s.used_this_frame = false;
                    s.frame_max_w = 0;
                    s.frame_max_h = 0;
                } else if now.saturating_sub(s.last_used_frame) >= FILTER_SCRATCH_IDLE_EVICT_FRAMES
                {
                    drop_slot = true;
                }
            }
            if drop_slot && let Some(old) = tex.take() {
                retired.push(old);
            }
        };
        let step_slot = |slot: &mut ScratchSlot, retired: &mut Vec<ScratchTex>| {
            step_tex(&mut slot.primary, retired);
            step_tex(&mut slot.alt, retired);
            slot.normalize();
        };
        for slot in &mut self.downsample_chain {
            step_slot(slot, &mut retired);
        }
        step_slot(&mut self.ping_a, &mut retired);
        step_slot(&mut self.ping_b, &mut retired);
        step_slot(&mut self.shadow_tmp, &mut retired);
        while self.downsample_chain.last().is_some_and(ScratchSlot::is_empty) {
            self.downsample_chain.pop();
        }
        retire_scratch_entries(ore, retired);
    }

    /// Aggregate backing bytes of existing scratch lanes that are NOT selected
    /// by the current filter invocation AND cannot be evicted by
    /// [`Self::trim_unneeded_this_frame_for_budget`] (in managed mode: lanes
    /// already used by earlier siblings this frame; in unmanaged mode: any
    /// surviving unselected lane).
    fn non_evictable_unneeded_bytes(
        &self,
        need_shadow: Option<u8>,
        need_ds_lanes: &[u8],
        need_ping_a: Option<u8>,
        need_ping_b: Option<u8>,
    ) -> u64 {
        let managed = self.managed_frames;
        let mut bytes = 0u64;
        let mut add_slot = |slot: &ScratchSlot, protected: Option<u8>| {
            if protected != Some(0)
                && let Some(s) = &slot.primary
                && (!managed || s.used_this_frame)
            {
                bytes = bytes.saturating_add(rgba_bytes(s.width, s.height));
            }
            if protected != Some(1)
                && let Some(s) = &slot.alt
                && (!managed || s.used_this_frame)
            {
                bytes = bytes.saturating_add(rgba_bytes(s.width, s.height));
            }
        };
        add_slot(&self.shadow_tmp, need_shadow);
        add_slot(&self.ping_a, need_ping_a);
        add_slot(&self.ping_b, need_ping_b);
        for (level, slot) in self.downsample_chain.iter().enumerate() {
            add_slot(slot, need_ds_lanes.get(level).copied());
        }
        bytes
    }

    /// Trims only lanes that are BOTH unused so far this frame AND not required
    /// by the current filter invocation so aggregate live scratch stays within
    /// `max_unneeded_bytes` without ever invalidating planned `Reuse` lanes.
    fn trim_unneeded_this_frame_for_budget(
        &mut self,
        ore: &OreContextHandle,
        max_unneeded_bytes: u64,
        need_shadow: Option<u8>,
        need_ds_lanes: &[u8],
        need_ping_a: Option<u8>,
        need_ping_b: Option<u8>,
    ) {
        let mut unneeded_bytes = 0u64;
        let mut add_unneeded = |slot: &ScratchSlot, protected: Option<u8>| {
            if protected != Some(0) && let Some(s) = &slot.primary {
                unneeded_bytes = unneeded_bytes.saturating_add(rgba_bytes(s.width, s.height));
            }
            if protected != Some(1) && let Some(s) = &slot.alt {
                unneeded_bytes = unneeded_bytes.saturating_add(rgba_bytes(s.width, s.height));
            }
        };
        add_unneeded(&self.shadow_tmp, need_shadow);
        add_unneeded(&self.ping_a, need_ping_a);
        add_unneeded(&self.ping_b, need_ping_b);
        for (level, slot) in self.downsample_chain.iter().enumerate() {
            add_unneeded(slot, need_ds_lanes.get(level).copied());
        }
        if unneeded_bytes <= max_unneeded_bytes {
            return;
        }
        let mut retired = Vec::new();
        let trim_tex = |tex: &mut Option<ScratchTex>,
                        unneeded_bytes: &mut u64,
                        retired: &mut Vec<ScratchTex>| {
            if *unneeded_bytes > max_unneeded_bytes
                && tex.as_ref().is_some_and(|s| !s.used_this_frame)
                && let Some(old) = tex.take()
            {
                *unneeded_bytes =
                    unneeded_bytes.saturating_sub(rgba_bytes(old.width, old.height));
                retired.push(old);
            }
        };
        let trim_slot = |slot: &mut ScratchSlot,
                         protected: Option<u8>,
                         unneeded_bytes: &mut u64,
                         retired: &mut Vec<ScratchTex>| {
            if protected != Some(1) {
                trim_tex(&mut slot.alt, unneeded_bytes, retired);
            }
            if protected != Some(0) {
                trim_tex(&mut slot.primary, unneeded_bytes, retired);
            }
        };
        trim_slot(&mut self.shadow_tmp, need_shadow, &mut unneeded_bytes, &mut retired);
        trim_slot(&mut self.ping_b, need_ping_b, &mut unneeded_bytes, &mut retired);
        trim_slot(&mut self.ping_a, need_ping_a, &mut unneeded_bytes, &mut retired);
        for (level, slot) in self.downsample_chain.iter_mut().enumerate().rev() {
            if unneeded_bytes <= max_unneeded_bytes {
                break;
            }
            trim_slot(
                slot,
                need_ds_lanes.get(level).copied(),
                &mut unneeded_bytes,
                &mut retired,
            );
        }
        while self.downsample_chain.last().is_some_and(ScratchSlot::is_empty) {
            self.downsample_chain.pop();
        }
        retire_scratch_entries(Some(ore), retired);
    }
}

#[derive(Default)]
struct FilterCanvasBgCache {
    // Consumer-before-producer drop order:
    // Cached bind groups (reference UBOs, shared scratch views, wrapped canvas views).
    cached_bind_groups: Vec<CachedFilterBgEntry>,
}

impl DeadCanvasCacheSweeper for RefCell<FilterCanvasBgCache> {
    fn sweep_dead_canvases(&self) {
        if let Ok(mut cache) = self.try_borrow_mut() {
            cache
                .cached_bind_groups
                .retain(|entry| entry.all_weaks_alive());
        }
    }
}

/// Per-element retained output (for static leaf-image caching or non-pooled
/// fallback), UBO pool, and BindGroup cache for CSS filters.
#[derive(Default)]
pub struct FilterSurfaceState {
    ore: Option<WeakOreContextHandle>,
    ore_format: Option<TextureFormat>,
    resources_commit_token: Option<Arc<DeferredFrameCommitToken>>,
    bg_sweeper_registry: Option<Weak<RefCell<SharedCanvasBindGroupRegistry>>>,
    // Consumer-before-producer drop order:
    // 1. Cached bind groups (weakly registered on OreContext)
    bg_cache: Rc<RefCell<FilterCanvasBgCache>>,
    // 2. Optional retained output target and UBO pool
    output: Option<RetainedTarget>,
    ubos: Vec<AnyResourceHandle>,
}

impl FilterSurfaceState {
    pub fn clear(&mut self) {
        self.bg_cache.borrow_mut().cached_bind_groups.clear();
        self.output = None;
        self.ubos.clear();
        self.ore = None;
        self.ore_format = None;
        self.resources_commit_token = None;
        self.bg_sweeper_registry = None;
    }

    /// Clears this surface like [`Self::clear`], recycling any retained output
    /// [`RenderCanvasHandle`] back into `pool` (after dropping dependent bind
    /// groups and the ORE target view) so future filters reuse its GPU textures.
    pub fn clear_into_pool(&mut self, pool: &mut dyn RenderCanvasPool) {
        self.bg_cache.borrow_mut().cached_bind_groups.clear();
        if let Some(out) = self.output.take() {
            recycle_retained_target(out, Some(pool));
        }
        self.ubos.clear();
        self.ore = None;
        self.ore_format = None;
        self.resources_commit_token = None;
        self.bg_sweeper_registry = None;
    }

    fn ensure_sweeper_registered(&mut self, ore: &OreContextHandle) {
        if self
            .bg_sweeper_registry
            .as_ref()
            .is_some_and(|w| w.strong_count() > 0)
        {
            return;
        }
        let weak: Weak<dyn DeadCanvasCacheSweeper> = Rc::downgrade(&self.bg_cache) as _;
        self.bg_sweeper_registry = Some(register_canvas_bg_sweeper(ore, weak));
    }

    fn ensure_ore(&mut self, ore: &OreContextHandle, format: TextureFormat) {
        let matches = self
            .ore
            .as_ref()
            .is_some_and(|w| weak_ore_matches(w, ore))
            && self.ore_format == Some(format);
        if !matches {
            self.clear();
            self.ore = Some(stable_ore_weak(ore));
            self.ore_format = Some(format);
        }
    }

    fn reconcile_deferred_caches(
        &mut self,
        is_recording: bool,
        current_token: Option<&Arc<DeferredFrameCommitToken>>,
        sampler_key: OreResourceKey,
    ) {
        let effective_token = if is_recording { current_token } else { None };
        if is_recording
            && self
                .resources_commit_token
                .as_ref()
                .is_some_and(|tok| !deferred_token_live(Some(tok), effective_token))
        {
            let ore = self.ore.clone();
            let ore_format = self.ore_format;
            self.clear();
            self.ore = ore;
            self.ore_format = ore_format;
            return;
        }
        let mut bg = self.bg_cache.borrow_mut();
        if !can_cache_deferred_bg(is_recording, current_token) {
            bg.cached_bind_groups.clear();
            return;
        }
        bg.cached_bind_groups.retain(|entry| {
            entry.key.sampler == sampler_key
                && deferred_token_live(entry.commit_token.as_ref(), effective_token)
                && entry.all_weaks_alive()
        });
    }

    /// Active rendered pixel dimensions inside `state.output`, if allocated.
    pub fn output_active_dimensions(&self) -> Option<(u32, u32)> {
        self.output
            .as_ref()
            .map(|out| (out.active_width, out.active_height))
    }

    /// Returns `true` when this surface retains any GPU resources (retained
    /// output target, UBOs, or cached BindGroups).
    #[inline]
    pub fn has_gpu_resources(&self) -> bool {
        self.output.is_some()
            || !self.ubos.is_empty()
            || !self.bg_cache.borrow().cached_bind_groups.is_empty()
    }

    /// Backing GPU texture dimensions of `state.output`, if allocated.
    pub fn output_backing_dimensions(&self) -> Option<(u32, u32)> {
        self.output.as_ref().map(|out| (out.width, out.height))
    }

    /// Returns the retained filtered output canvas, if allocated.
    pub fn output_canvas(&self) -> Option<&RenderCanvasHandle> {
        self.output.as_ref().map(|out| &out.canvas)
    }

    /// Records that the currently open deferred frame sampled this surface's
    /// retained output canvas (e.g. a warm static leaf-image filter cache hit),
    /// keeping it pinned in `in_use` if later evicted, slept, or retired in the
    /// same deferred frame.
    pub fn record_deferred_use(&mut self, token: Option<&Arc<DeferredFrameCommitToken>>) {
        if let (Some(out), Some(tok)) = (self.output.as_mut(), token) {
            out.record_deferred_use(tok);
        }
    }

    /// Returns `true` when this surface's retained output belongs to `ore` and
    /// its current canvas target format.
    pub fn matches_ore_context(&self, ore: &OreContextHandle) -> bool {
        let format = ore.borrow().canvasTargetFormat();
        self.ore
            .as_ref()
            .is_some_and(|w| weak_ore_matches(w, ore))
            && self.ore_format == Some(format)
    }

    /// Returns `true` if this surface retains private intermediate scratch
    /// textures. Intermediate scratch textures are now pooled centrally on
    /// [`FilterGpuCache`], so per-surface scratch retention is always `false`.
    pub fn has_scratch(&self) -> bool {
        false
    }

    /// Drops this surface's cached filter BindGroups while keeping any retained
    /// `output` canvas intact.
    pub fn release_scratch(&mut self) {
        self.bg_cache.borrow_mut().cached_bind_groups.clear();
    }

    /// Returns `true` when `state.output` carries oversized bucketed backing
    /// headroom and `hit_streak` has reached `FILTER_TARGET`'s settle/fast shrink
    /// threshold, allowing the caller to drop the oversized backing and re-render
    /// once at exact active dimensions.
    pub fn should_shrink_settled_output(&self, hit_streak: u16) -> bool {
        let Some(out) = self.output.as_ref() else {
            return false;
        };
        if out.width <= out.active_width && out.height <= out.active_height {
            return false;
        }
        let backing_bytes = rgba_bytes(out.width, out.height);
        let active_bytes = rgba_bytes(out.active_width, out.active_height);
        let excess_bytes = backing_bytes.saturating_sub(active_bytes);
        let policy = CapacityReusePolicy::FILTER_TARGET;
        let fast_shrink = backing_bytes > active_bytes.saturating_mul(2)
            && excess_bytes >= policy.fast_shrink_min_excess_bytes;
        let threshold = if fast_shrink {
            policy.fast_shrink_frames
        } else {
            policy.settle_shrink_frames
        };
        hit_streak >= threshold
    }

    /// Approximate GPU target bytes currently retained by this filter surface's
    /// dedicated `output` target (`0` for transient pooled filters).
    pub fn retained_bytes(&self) -> u64 {
        self.output
            .as_ref()
            .map_or(0, |out| rgba_bytes(out.width, out.height))
    }
}

struct CompiledPassPipeline {
    layout: AnyResourceHandle,
    pipeline: AnyResourceHandle,
}

struct CompiledFilterPipelines {
    ore_key: (usize, TextureFormat),
    _shader: ExactGpuCanvasShaderOccurrence,
    downsample: CompiledPassPipeline,
    gaussian: CompiledPassPipeline,
    color_matrix: CompiledPassPipeline,
    drop_shadow: CompiledPassPipeline,
    linear_clamp_sampler: AnyResourceHandle,
}

struct SharedFilterPipelineEntry {
    target_format: TextureFormat,
    pipelines: Rc<CompiledFilterPipelines>,
    commit_token: Option<Arc<DeferredFrameCommitToken>>,
}

/// Bounded per-`OreContext` shared cache for the built-in 4-pass `css_filter.rstb`
/// pipelines (at most one compiled entry per `TextureFormat`).
#[derive(Default)]
struct SharedFilterPipelineCache {
    entries: Vec<SharedFilterPipelineEntry>,
}

impl SharedFilterPipelineCache {
    fn prune_abandoned(&mut self, current_token: Option<&Arc<DeferredFrameCommitToken>>) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|e| deferred_token_live(e.commit_token.as_ref(), current_token));
        self.entries.len() != before
    }

    fn get(
        &self,
        format: TextureFormat,
        current_token: Option<&Arc<DeferredFrameCommitToken>>,
    ) -> Option<(
        Rc<CompiledFilterPipelines>,
        Option<Arc<DeferredFrameCommitToken>>,
    )> {
        self.entries
            .iter()
            .find(|e| {
                e.target_format == format
                    && deferred_token_live(e.commit_token.as_ref(), current_token)
            })
            .map(|e| (Rc::clone(&e.pipelines), e.commit_token.clone()))
    }

    fn upsert(
        &mut self,
        target_format: TextureFormat,
        pipelines: Rc<CompiledFilterPipelines>,
        commit_token: Option<Arc<DeferredFrameCommitToken>>,
    ) {
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.target_format == target_format)
        {
            existing.pipelines = pipelines;
            existing.commit_token = commit_token;
            return;
        }
        // Bounded to distinct render-target formats (<= 4 in practice).
        if self.entries.len() >= 8 {
            self.entries.remove(0);
        }
        self.entries.push(SharedFilterPipelineEntry {
            target_format,
            pipelines,
            commit_token,
        });
    }
}

/// Per-`OreContext` deduplication set recording which `TextureFormat`s have
/// already enqueued off-thread `css_filter.rstb` prewarming on that device at
/// `eviction_gen`.
#[derive(Default)]
struct SharedFilterPrewarmState {
    prewarmed_formats: Vec<TextureFormat>,
    eviction_gen: u64,
}

/// Shared ORE pipeline cache for all built-in CSS `filter:` and `backdrop-filter:`
/// passes in a scene, backed by an `OreContext`-shared pipeline cache and
/// asynchronous off-thread PSO prewarming so route transitions and first blur
/// frames incur zero warm shader/PSO compilation hitches.
#[derive(Default)]
pub struct FilterGpuCache {
    ore: Option<WeakOreContextHandle>,
    // Consumer-before-producer drop order:
    // 1. Shared weak-keyed wrapped canvas sample/color views (registered on OreContext)
    view_sweeper_registry: Option<Weak<RefCell<SharedCanvasBindGroupRegistry>>>,
    view_cache: Rc<RefCell<SharedCanvasViewCache>>,
    // 2. Shared intermediate blur/drop-shadow ORE scratch textures across all scene filters
    scratch_pool: FilterScratchPool,
    // 3. Compiled filter pipelines
    pipelines: Option<Rc<CompiledFilterPipelines>>,
    pipelines_commit_token: Option<Arc<DeferredFrameCommitToken>>,
    pipeline_generation: u64,
}

impl FilterGpuCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Advances the shared filter scratch pool frame clock, evaluating per-frame
    /// high-water shrink decisions and evicting scratch textures idle for at
    /// least [`FILTER_SCRATCH_IDLE_EVICT_FRAMES`].
    pub fn begin_frame(&mut self) {
        let ore = self.ore.as_ref().and_then(Weak::upgrade);
        self.scratch_pool.begin_frame(ore.as_ref());
    }

    /// Returns `true` if any shared intermediate blur/drop-shadow scratch
    /// textures are currently retained.
    #[inline]
    pub fn has_scratch(&self) -> bool {
        self.scratch_pool.has_scratch()
    }

    /// Approximate GPU bytes currently retained in the shared intermediate
    /// blur/drop-shadow scratch pool.
    #[inline]
    pub fn scratch_retained_bytes(&self) -> u64 {
        self.scratch_pool.retained_bytes()
    }

    /// Releases all shared intermediate blur/drop-shadow scratch textures
    /// (sweeping any dependent cached filter BindGroups before dropping views
    /// and textures).
    pub fn release_scratch(&mut self) {
        let ore = self.ore.as_ref().and_then(Weak::upgrade);
        self.scratch_pool.release_all(ore.as_ref());
    }

    fn ensure_view_sweeper_registered(&mut self, ore: &OreContextHandle) {
        if self
            .view_sweeper_registry
            .as_ref()
            .is_some_and(|w| w.strong_count() > 0)
        {
            return;
        }
        let weak: Weak<dyn DeadCanvasCacheSweeper> = Rc::downgrade(&self.view_cache) as _;
        self.view_sweeper_registry = Some(register_canvas_bg_sweeper(ore, weak));
    }

    pub fn clear(&mut self) {
        let ore = self.ore.as_ref().and_then(Weak::upgrade);
        self.view_cache.borrow_mut().clear();
        self.view_sweeper_registry = None;
        self.scratch_pool.clear(ore.as_ref());
        if let Some(ore) = ore {
            let shared = ore
                .borrow()
                .contextBase()
                .sharedCache::<SharedFilterPipelineCache>();
            shared.borrow_mut().entries.clear();
        }
        self.ore = None;
        self.pipelines = None;
        self.pipelines_commit_token = None;
    }

    /// Sweeps dead-canvas BindGroup and sample-view caches registered on the
    /// active `OreContext`, immediately releasing native GPU textures for
    /// evicted pooled canvases even on culled or idle surfaces.
    pub fn sweep_dead_canvas_caches(&self) {
        if let Some(ore) = self.ore.as_ref().and_then(Weak::upgrade) {
            sweep_dead_canvas_bind_groups(&ore);
        }
    }

    /// Eviction-gated variant of [`Self::sweep_dead_canvas_caches`]: O(1) no-op
    /// unless a pooled canvas was evicted since the active `OreContext`'s last sweep.
    pub fn sweep_dead_canvas_caches_if_evicted(&self) {
        if let Some(ore) = self.ore.as_ref().and_then(Weak::upgrade) {
            sweep_dead_canvas_bind_groups_if_evicted(&ore);
        }
    }

    #[inline]
    pub fn has_pipelines(&self) -> bool {
        self.pipelines.is_some()
    }

    /// Monotonic counter incremented every time [`Self::ensure_pipelines`]
    /// compiles fresh ORE filter pipelines (not incremented on shared-cache hit).
    #[inline]
    pub fn pipeline_generation(&self) -> u64 {
        self.pipeline_generation
    }

    /// Deferred frame commit token associated with the active cached pipelines, if any.
    #[inline]
    pub fn pipelines_commit_token(&self) -> Option<Arc<DeferredFrameCommitToken>> {
        self.pipelines_commit_token.clone()
    }

    /// Enqueues asynchronous off-thread compilation of the built-in
    /// `css_filter.rstb` shader library and all 4 pass PSOs (`fs_downsample`,
    /// `fs_gaussian`, `fs_color_matrix`, `fs_drop_shadow`) once per
    /// `(OreContext, TextureFormat)` on backends that support background
    /// prewarming (e.g. Apple Metal `ContextMetal`).
    ///
    /// Returns `true` when already prewarmed or newly admitted, and `false`
    /// when unsupported or temporarily declined by bounded prewarm capacity.
    pub fn prewarm_pipelines(&mut self, factory: &mut dyn Factory) -> bool {
        let Some(prewarm_ore) = resolve_prewarm_ore(factory) else {
            return false;
        };
        let (supports, has_capacity, eviction_gen, profile, target_format) = {
            let ctx = prewarm_ore.borrow();
            (
                ctx.supportsShaderPrewarm(),
                ctx.hasShaderPrewarmCapacity(),
                ctx.shaderPrewarmEvictionGeneration(),
                profile_for_target(ctx.shaderTarget()),
                ctx.canvasTargetFormat(),
            )
        };
        if !supports {
            return false;
        }
        let prewarm_state = prewarm_ore
            .borrow()
            .contextBase()
            .sharedCache::<SharedFilterPrewarmState>();
        {
            let mut state = prewarm_state.borrow_mut();
            if state.eviction_gen != eviction_gen {
                state.prewarmed_formats.clear();
                state.eviction_gen = eviction_gen;
            }
            if state.prewarmed_formats.contains(&target_format) {
                return true;
            }
        }
        if !has_capacity {
            return false;
        }
        let Ok(artifact) = decode_builtin_filter_artifact(builtin_css_filter_rstb(), profile)
        else {
            return false;
        };
        let source_bytes: &[u8] = match &artifact {
            GpuCanvasShaderArtifact::TrustedAppleMetal(s) => s.source().as_bytes(),
            GpuCanvasShaderArtifact::WebGpu(s) => s.source.as_bytes(),
            GpuCanvasShaderArtifact::TrustedVulkanSpirV(s) => s.code(),
            GpuCanvasShaderArtifact::WebGl2(_) => return false,
        };
        let pick_physical = |stage: GpuCanvasShaderStage, logical: &str| -> Option<String> {
            artifact
                .entries()
                .iter()
                .find(|e| e.stage == stage && e.logical_entry_point == logical)
                .map(|e| e.physical_entry_point.clone())
        };
        let Some(vs_entry) = pick_physical(GpuCanvasShaderStage::Vertex, "vs_main") else {
            return false;
        };
        const PASSES: [(&str, &str); 4] = [
            ("fs_downsample", "nux.css_filter.down"),
            ("fs_gaussian", "nux.css_filter.gauss"),
            ("fs_color_matrix", "nux.css_filter.cm"),
            ("fs_drop_shadow", "nux.css_filter.shadow"),
        ];
        let mut all_admitted = true;
        for (logical_fs, label) in PASSES {
            let Some(fs_entry) = pick_physical(GpuCanvasShaderStage::Fragment, logical_fs) else {
                return false;
            };
            let hint = ShaderPrewarmPipelineHint {
                vertex_entry: vs_entry.clone(),
                fragment_entry: Some(fs_entry),
                vertex_buffers: Vec::new(),
                color_targets: vec![ColorTargetState {
                    format: target_format,
                    blendEnabled: false,
                    blend: BlendState::default(),
                    writeMask: ColorWriteMask::all,
                }],
                depth_format: DepthStencilState::default().format,
                sample_count: 1,
                label: Some(label.to_owned()),
                speculative: false,
            };
            let admitted = prewarm_ore
                .borrow_mut()
                .prewarmShaderSource(source_bytes, Some(&hint));
            if !admitted {
                all_admitted = false;
                break;
            }
        }
        if all_admitted {
            let final_eviction_gen = prewarm_ore.borrow().shaderPrewarmEvictionGeneration();
            let mut state = prewarm_state.borrow_mut();
            if state.eviction_gen != final_eviction_gen {
                state.prewarmed_formats.clear();
                state.eviction_gen = final_eviction_gen;
            }
            if !state.prewarmed_formats.contains(&target_format) {
                state.prewarmed_formats.push(target_format);
            }
        }
        all_admitted
    }

    fn ensure_pipelines(
        &mut self,
        ore: &OreContextHandle,
        current_token: Option<&Arc<DeferredFrameCommitToken>>,
    ) -> Result<(usize, TextureFormat), String> {
        let stable_weak = stable_ore_weak(ore);
        let ore_ptr = stable_weak.as_ptr() as *const () as usize;
        let (profile, target_format) = {
            let ctx = ore.borrow();
            (
                profile_for_target(ctx.shaderTarget()),
                ctx.canvasTargetFormat(),
            )
        };
        let key = (ore_ptr, target_format);
        let same_ore = self
            .ore
            .as_ref()
            .is_some_and(|w| weak_ore_matches(w, ore));
        if same_ore
            && self.pipelines.as_ref().is_some_and(|p| p.ore_key == key)
            && deferred_token_live(self.pipelines_commit_token.as_ref(), current_token)
        {
            return Ok(key);
        }
        if !same_ore {
            let old_ore = self.ore.as_ref().and_then(Weak::upgrade);
            self.view_cache.borrow_mut().clear();
            self.view_sweeper_registry = None;
            self.scratch_pool.clear(old_ore.as_ref());
        } else if self
            .pipelines
            .as_ref()
            .is_some_and(|p| p.ore_key.1 != target_format)
        {
            self.view_cache.borrow_mut().clear();
        }
        let shared = ore
            .borrow()
            .contextBase()
            .sharedCache::<SharedFilterPipelineCache>();
        let pruned = shared.borrow_mut().prune_abandoned(current_token);
        if pruned {
            ore.borrow().clearInternedBindGroupLayouts();
        }
        if let Some((compiled, entry_token)) = shared.borrow().get(target_format, current_token) {
            self.ore = Some(stable_weak);
            self.pipelines = Some(compiled);
            self.pipelines_commit_token = entry_token;
            return Ok(key);
        }
        let compiled = Rc::new(compile_filter_pipelines(ore, key, profile, target_format)?);
        shared
            .borrow_mut()
            .upsert(target_format, Rc::clone(&compiled), current_token.cloned());
        self.ore = Some(stable_weak);
        self.pipelines = Some(compiled);
        self.pipelines_commit_token = current_token.cloned();
        self.pipeline_generation = self.pipeline_generation.wrapping_add(1);
        Ok(key)
    }

    /// Ensures the built-in 4-pass `css_filter.rstb` ORE pipelines are ready on
    /// `factory.ore()`, hitting the shared `OreContext` cache (or warm backend
    /// prewarm cache) when available. Returns `Ok(true)` when live ORE pipelines
    /// are ready, or `Ok(false)` on headless factories without ORE.
    pub fn ensure_pipelines_ready(&mut self, factory: &mut dyn Factory) -> Result<bool, String> {
        let Some(ore) = factory.ore() else {
            return Ok(false);
        };
        let current_token = factory
            .canvas_content_host()
            .and_then(|h| h.borrow().deferred_frame_commit_token());
        let _ = self.ensure_pipelines(&ore, current_token.as_ref())?;
        Ok(true)
    }

    /// Executes an element CSS `filter:` chain (`blur`, `drop-shadow`, and/or
    /// `5x4` color matrix) reading from `source_canvas` (optionally restricted to
    /// its active top-left sub-rectangle `source_active_size` when `source_canvas`
    /// comes from a bucketed pool capture) and writing the filtered output into
    /// `state.output`.
    ///
    /// Returns `Ok(Some(FilterPassOutput))` on live ORE factories, or `Ok(None)`
    /// cleanly on headless/recording factories (`factory.ore().is_none()`).
    pub fn execute_element_filter(
        &mut self,
        factory: &mut dyn Factory,
        state: &mut FilterSurfaceState,
        source_canvas: &RenderCanvasHandle,
        source_active_size: Option<(u32, u32)>,
        spec: &CssFilterSpec,
    ) -> Result<Option<FilterPassOutput>, String> {
        self.execute_element_filter_with_pool(
            factory,
            state,
            source_canvas,
            source_active_size,
            spec,
            None,
            true,
        )
    }

    /// Executes an element CSS `filter:` chain, pooling intermediate blur/shadow
    /// ORE scratch textures on [`FilterGpuCache`] and leasing transient per-frame
    /// output canvases from `output_pool` when `!retain_output` (or adopting and
    /// recycling retained canvases through `output_pool` when `retain_output`).
    #[allow(clippy::too_many_arguments)]
    pub fn execute_element_filter_with_pool<'p>(
        &mut self,
        factory: &mut dyn Factory,
        state: &mut FilterSurfaceState,
        source_canvas: &RenderCanvasHandle,
        source_active_size: Option<(u32, u32)>,
        spec: &CssFilterSpec,
        output_pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
        retain_output: bool,
    ) -> Result<Option<FilterPassOutput>, String> {
        if !spec.is_active() {
            return Ok(None);
        }
        let (src_backing_w, src_backing_h) = {
            let c = source_canvas.borrow();
            (c.width(), c.height())
        };
        if src_backing_w == 0 || src_backing_h == 0 {
            return Ok(None);
        }
        let (src_w, src_h) = match source_active_size {
            Some((aw, ah)) => (aw.min(src_backing_w), ah.min(src_backing_h)),
            None => (src_backing_w, src_backing_h),
        };
        if src_w == 0 || src_h == 0 {
            return Ok(None);
        }
        let Some(ore) = factory.ore() else {
            return Ok(None);
        };
        let has_blur = spec.blur_px.is_finite() && spec.blur_px > 0.01;
        let has_cm = !spec.color_matrix.is_identity();
        let shadow = spec.drop_shadow.filter(|s| s.is_active());
        let shadow_sched = shadow
            .filter(|s| s.blur_px.is_finite() && s.blur_px > 0.01)
            .map(|s| plan_gaussian_schedule(s.blur_px, spec.min_decimation_k));
        let elem_sched = has_blur.then(|| plan_gaussian_schedule(spec.blur_px, spec.min_decimation_k));

        let max_downsample_k = shadow_sched
            .map_or(0, |s| s.decimation_k as usize)
            .max(elem_sched.map_or(0, |s| s.decimation_k as usize));
        let downsample_reqs = build_downsample_dims(src_w, src_h, max_downsample_k);
        let work_dims_for = |sched: GaussianTapSchedule| -> (u32, u32) {
            if sched.decimation_k == 0 {
                (src_w, src_h)
            } else {
                downsample_reqs
                    .get((sched.decimation_k as usize).saturating_sub(1))
                    .copied()
                    .unwrap_or((1, 1))
            }
        };
        let shadow_work_dims = shadow_sched.map(work_dims_for);
        let elem_work_dims = elem_sched.map(work_dims_for);
        let ping_a_req = match (shadow_work_dims, elem_work_dims) {
            (Some((sw, sh)), Some((ew, eh))) => Some((sw.max(ew), sh.max(eh))),
            (Some(d), None) | (None, Some(d)) => Some(d),
            (None, None) => None,
        };
        let ping_b_req = shadow_work_dims;
        let shadow_tmp_req = (shadow.is_some() && has_blur).then_some((src_w, src_h));

        // Preflight aggregate GPU target bytes (actual source backing + output +
        // blur chain + optional shadow intermediate) against the unified 64 MiB
        // shader-target cap so extreme 4K captures degrade gracefully instead of
        // over-allocating VRAM.
        let source_backing_bytes = rgba_bytes(src_backing_w, src_backing_h);
        let exact_retained_bytes = exact_filter_retained_bytes(
            (src_w, src_h),
            shadow_tmp_req,
            &downsample_reqs,
            ping_a_req,
            ping_b_req,
        );
        let exact_total_bytes = source_backing_bytes.saturating_add(exact_retained_bytes);
        if exact_total_bytes > crate::shader_hook_runner::MAX_SHADER_AGGREGATE_TARGET_BYTES {
            return Err(format!(
                "css_filter target allocation ({exact_total_bytes} bytes) exceeds {} byte budget",
                crate::shader_hook_runner::MAX_SHADER_AGGREGATE_TARGET_BYTES
            ));
        }
        let current_token = factory
            .canvas_content_host()
            .and_then(|h| h.borrow().deferred_frame_commit_token());
        let (_, target_format) = self.ensure_pipelines(&ore, current_token.as_ref())?;
        maybe_sweep_dead_canvas_bind_groups_for_frame(
            &ore,
            current_token.as_ref(),
            factory.render_frame_id(),
        );
        let (is_recording, can_cache_canvas_views) = {
            let ctx = ore.borrow();
            (
                ctx.isRecording(),
                can_cache_canvas_sample_views(&*ctx, current_token.as_ref()),
            )
        };
        let bg_ctx = FilterBgCacheCtx {
            is_recording,
            can_cache_bg: can_cache_deferred_bg(is_recording, current_token.as_ref()),
            can_cache_canvas_views,
            commit_token: if is_recording {
                current_token.as_ref()
            } else {
                None
            },
        };
        let Some(pipelines) = self.pipelines.as_ref().map(Rc::clone) else {
            return Ok(None);
        };
        let sampler_key = ore_resource_key(&pipelines.linear_clamp_sampler);
        state.ensure_ore(&ore, target_format);
        state.reconcile_deferred_caches(is_recording, current_token.as_ref(), sampler_key);
        self.view_cache
            .borrow_mut()
            .prune(is_recording, can_cache_canvas_views, current_token.as_ref());

        let mut output_pool = output_pool;
        if let Some(pool) = output_pool.as_deref_mut() {
            pool.sync_render_domain(factory);
        }
        let max_dim = factory
            .canvas_content_host()
            .map_or(4096, |h| h.borrow().max_canvas_dim())
            .max(1);
        let retained_budget = crate::shader_hook_runner::MAX_SHADER_AGGREGATE_TARGET_BYTES
            .saturating_sub(source_backing_bytes);
        let prepared = prepare_filter_targets(
            factory,
            &ore,
            &mut self.scratch_pool,
            &self.view_cache,
            &mut self.view_sweeper_registry,
            state,
            (src_w, src_h),
            shadow_tmp_req,
            &downsample_reqs,
            ping_a_req,
            ping_b_req,
            target_format,
            max_dim,
            retained_budget,
            bg_ctx,
            output_pool,
            retain_output,
        )?;
        if prepared.allocated_surface_resource && is_recording {
            state.resources_commit_token = current_token.clone();
        }
        let out_view = prepared.out_view;
        let out_canvas = prepared.out_canvas;
        let (out_bw, out_bh) = (prepared.out_bw, prepared.out_bh);

        let (src_input, pending_canvas_view) = resolve_filter_canvas_input(
            &ore,
            &self.view_cache,
            source_canvas,
            bg_ctx,
            "css_filter failed to wrap source canvas",
        )?;
        let (src_uv_rect, src_uv_bounds) =
            subrect_uv_and_bounds(src_w, src_h, src_backing_w, src_backing_h);

        let mut ubo_cursor = 0usize;

        // Step 1: If drop-shadow is active, blur source alpha (or use sharp source if shadow.blur == 0)
        // and composite tinted shadow under sharp source.
        // If blur or color-matrix also follows (or stands alone), chain cleanly into `out_view`.
        if let Some(ds) = shadow {
            let (ds_target_view, ds_target_liveness, ds_target_bw, ds_target_bh) = if has_blur {
                self.scratch_pool
                    .shadow_tmp
                    .active()
                    .map(|t| (t.view.clone(), Some(Rc::downgrade(&t.liveness)), t.width, t.height))
                    .ok_or_else(|| {
                        "css_filter missing drop-shadow intermediate target".to_owned()
                    })?
            } else {
                (out_view.clone(), None, out_bw, out_bh)
            };

            let (shadow_src_input, sh_uv_rect, sh_uv_bounds) = if let Some(s_sched) = shadow_sched {
                let (view, liveness, sh_aw, sh_ah, sh_bw, sh_bh) = run_blur_chain(
                    &ore,
                    &pipelines,
                    &self.scratch_pool,
                    state,
                    &mut ubo_cursor,
                    &src_input,
                    src_w,
                    src_h,
                    src_uv_rect,
                    s_sched,
                    None,
                    None,
                    bg_ctx,
                )?;
                let (r, b) = subrect_uv_and_bounds(sh_aw, sh_ah, sh_bw, sh_bh);
                (
                    FilterTexInput::scratch(view, liveness.unwrap_or_default()),
                    r,
                    b,
                )
            } else {
                (src_input.clone(), src_uv_rect, src_uv_bounds)
            };

            let (sa, sr, sg, sb) = unpack_argb_straight(ds.color);
            let dx_uv = ds.offset_x_px / src_w.max(1) as f32;
            let dy_uv = ds.offset_y_px / src_h.max(1) as f32;
            let fuse_cm_now = !has_blur && has_cm;
            let ubo_data = FilterUniformData {
                uv_rect: src_uv_rect,
                uv_bounds: src_uv_bounds,
                pass_info: [0.0, 0.0, 0.0, if fuse_cm_now { 1.0 } else { 0.0 }],
                tap_weights_a: sh_uv_rect,
                tap_weights_b: sh_uv_bounds,
                tap_offsets_a: [0.0; 4],
                tap_offsets_b: [0.0; 4],
                cm: if fuse_cm_now {
                    spec.color_matrix
                } else {
                    ColorMatrix5x4::IDENTITY
                },
                shadow_color: [sr, sg, sb, sa],
                shadow_params: [dx_uv, dy_uv, 0.0, 0.0],
            };
            run_two_tex_pass(
                &ore,
                &pipelines.drop_shadow,
                &pipelines.linear_clamp_sampler,
                state,
                &mut ubo_cursor,
                &shadow_src_input,
                &src_input,
                &ds_target_view,
                src_w,
                src_h,
                ds_target_bw,
                ds_target_bh,
                &ubo_data,
                bg_ctx,
            )?;

            if let Some(e_sched) = elem_sched {
                let cm_opt = has_cm.then_some(spec.color_matrix);
                let (st_uv_rect, _) =
                    subrect_uv_and_bounds(src_w, src_h, ds_target_bw, ds_target_bh);
                let ds_input = FilterTexInput::scratch(
                    ds_target_view,
                    ds_target_liveness.unwrap_or_default(),
                );
                let _ = run_blur_chain(
                    &ore,
                    &pipelines,
                    &self.scratch_pool,
                    state,
                    &mut ubo_cursor,
                    &ds_input,
                    src_w,
                    src_h,
                    st_uv_rect,
                    e_sched,
                    cm_opt,
                    Some((&out_view, src_w, src_h, out_bw, out_bh)),
                    bg_ctx,
                )?;
            }
        } else if let Some(e_sched) = elem_sched {
            let cm_opt = has_cm.then_some(spec.color_matrix);
            let _ = run_blur_chain(
                &ore,
                &pipelines,
                &self.scratch_pool,
                state,
                &mut ubo_cursor,
                &src_input,
                src_w,
                src_h,
                src_uv_rect,
                e_sched,
                cm_opt,
                Some((&out_view, src_w, src_h, out_bw, out_bh)),
                bg_ctx,
            )?;
        } else if has_cm {
            let ubo_data = FilterUniformData {
                uv_rect: src_uv_rect,
                uv_bounds: src_uv_bounds,
                pass_info: [0.0, 0.0, 0.0, 1.0],
                tap_weights_a: [1.0, 0.0, 0.0, 0.0],
                tap_weights_b: [0.0; 4],
                tap_offsets_a: [0.0; 4],
                tap_offsets_b: [0.0; 4],
                cm: spec.color_matrix,
                shadow_color: [0.0; 4],
                shadow_params: [0.0; 4],
            };
            run_single_tex_pass(
                &ore,
                &pipelines.color_matrix,
                &pipelines.linear_clamp_sampler,
                state,
                &mut ubo_cursor,
                &src_input,
                &out_view,
                src_w,
                src_h,
                out_bw,
                out_bh,
                &ubo_data,
                bg_ctx,
            )?;
        }

        if let Some(view) = pending_canvas_view {
            insert_cached_canvas_view(
                &mut self.view_cache.borrow_mut().sample_views,
                MAX_CACHED_SHARED_CANVAS_VIEWS,
                source_canvas,
                view,
                bg_ctx.commit_token.cloned(),
            );
        }
        if !self.view_cache.borrow().is_empty() {
            self.ensure_view_sweeper_registered(&ore);
        }
        if state
            .bg_cache
            .borrow()
            .cached_bind_groups
            .iter()
            .any(CachedFilterBgEntry::has_any_weak)
        {
            state.ensure_sweeper_registered(&ore);
        }

        factory.scrub_state_after_ore();
        Ok(Some(FilterPassOutput {
            canvas: out_canvas,
            active_width: src_w,
            active_height: src_h,
        }))
    }

    /// Executes a `backdrop-filter:` pass reading `spec.roi_uv` from `scene_canvas`
    /// and writing the blurred + color-matrixed result into a compact target of
    /// `(out_w, out_h)` device pixels (decimated to `(final_w, final_h)` when
    /// blurred).
    pub fn execute_backdrop_filter(
        &mut self,
        factory: &mut dyn Factory,
        state: &mut FilterSurfaceState,
        scene_canvas: &RenderCanvasHandle,
        out_w: u32,
        out_h: u32,
        spec: &BackdropFilterSpec,
    ) -> Result<Option<FilterPassOutput>, String> {
        self.execute_backdrop_filter_with_pool(
            factory,
            state,
            scene_canvas,
            out_w,
            out_h,
            spec,
            None,
        )
    }

    /// Executes a `backdrop-filter:` pass using [`FilterGpuCache`]'s shared
    /// scratch pyramid and leasing transient output canvases from `output_pool`
    /// when provided.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_backdrop_filter_with_pool<'p>(
        &mut self,
        factory: &mut dyn Factory,
        state: &mut FilterSurfaceState,
        scene_canvas: &RenderCanvasHandle,
        out_w: u32,
        out_h: u32,
        spec: &BackdropFilterSpec,
        output_pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    ) -> Result<Option<FilterPassOutput>, String> {
        if !spec.is_active() || out_w == 0 || out_h == 0 {
            return Ok(None);
        }
        let (src_w, src_h) = {
            let c = scene_canvas.borrow();
            (c.width(), c.height())
        };
        if src_w == 0 || src_h == 0 {
            return Ok(None);
        }
        let Some(ore) = factory.ore() else {
            return Ok(None);
        };

        let has_blur = spec.blur_px.is_finite() && spec.blur_px > 0.01;
        let has_cm = !spec.color_matrix.is_identity();
        let schedule = if has_blur {
            Some(plan_gaussian_schedule(spec.blur_px, spec.min_decimation_k))
        } else {
            None
        };
        let downsample_k = schedule.map_or(0, |s| s.decimation_k as usize);
        let downsample_reqs = build_downsample_dims(out_w, out_h, downsample_k);
        // Output canvas stays at the working decimated resolution so Rive's
        // hardware bilinear sampler upsamples it cleanly during vector-clipped composite!
        let (final_w, final_h) = if downsample_k > 0 {
            downsample_reqs
                .get(downsample_k.saturating_sub(1))
                .copied()
                .unwrap_or((1, 1))
        } else {
            (out_w, out_h)
        };
        let ping_a_req = has_blur.then_some((final_w, final_h));
        let exact_retained_bytes = exact_filter_retained_bytes(
            (final_w, final_h),
            None,
            &downsample_reqs,
            ping_a_req,
            None,
        );
        if exact_retained_bytes > crate::shader_hook_runner::MAX_SHADER_AGGREGATE_TARGET_BYTES {
            return Err(format!(
                "backdrop_filter target allocation ({exact_retained_bytes} bytes) exceeds {} byte budget",
                crate::shader_hook_runner::MAX_SHADER_AGGREGATE_TARGET_BYTES
            ));
        }

        let current_token = factory
            .canvas_content_host()
            .and_then(|h| h.borrow().deferred_frame_commit_token());
        let (_, target_format) = self.ensure_pipelines(&ore, current_token.as_ref())?;
        maybe_sweep_dead_canvas_bind_groups_for_frame(
            &ore,
            current_token.as_ref(),
            factory.render_frame_id(),
        );
        let (is_recording, can_cache_canvas_views) = {
            let ctx = ore.borrow();
            (
                ctx.isRecording(),
                can_cache_canvas_sample_views(&*ctx, current_token.as_ref()),
            )
        };
        let bg_ctx = FilterBgCacheCtx {
            is_recording,
            can_cache_bg: can_cache_deferred_bg(is_recording, current_token.as_ref()),
            can_cache_canvas_views,
            commit_token: if is_recording {
                current_token.as_ref()
            } else {
                None
            },
        };
        let Some(pipelines) = self.pipelines.as_ref().map(Rc::clone) else {
            return Ok(None);
        };
        let sampler_key = ore_resource_key(&pipelines.linear_clamp_sampler);
        state.ensure_ore(&ore, target_format);
        state.reconcile_deferred_caches(is_recording, current_token.as_ref(), sampler_key);
        self.view_cache
            .borrow_mut()
            .prune(is_recording, can_cache_canvas_views, current_token.as_ref());

        let mut output_pool = output_pool;
        if let Some(pool) = output_pool.as_deref_mut() {
            pool.sync_render_domain(factory);
        }
        let max_dim = factory
            .canvas_content_host()
            .map_or(4096, |h| h.borrow().max_canvas_dim())
            .max(1);
        let retain_output = output_pool.is_none();
        let prepared = prepare_filter_targets(
            factory,
            &ore,
            &mut self.scratch_pool,
            &self.view_cache,
            &mut self.view_sweeper_registry,
            state,
            (final_w, final_h),
            None,
            &downsample_reqs,
            ping_a_req,
            None,
            target_format,
            max_dim,
            crate::shader_hook_runner::MAX_SHADER_AGGREGATE_TARGET_BYTES,
            bg_ctx,
            output_pool,
            retain_output,
        )?;
        if prepared.allocated_surface_resource && is_recording {
            state.resources_commit_token = current_token.clone();
        }
        let out_view = prepared.out_view;
        let out_canvas = prepared.out_canvas;
        let (out_bw, out_bh) = (prepared.out_bw, prepared.out_bh);
        let (src_input, pending_canvas_view) = resolve_filter_canvas_input(
            &ore,
            &self.view_cache,
            scene_canvas,
            bg_ctx,
            "backdrop_filter failed to wrap scene canvas",
        )?;

        let mut ubo_cursor = 0usize;
        if let Some(sched) = schedule {
            let cm_opt = has_cm.then_some(spec.color_matrix);
            let _ = run_blur_chain(
                &ore,
                &pipelines,
                &self.scratch_pool,
                state,
                &mut ubo_cursor,
                &src_input,
                out_w,
                out_h,
                spec.roi_uv,
                sched,
                cm_opt,
                Some((&out_view, final_w, final_h, out_bw, out_bh)),
                bg_ctx,
            )?;
        } else if has_cm {
            let half_u = 0.5 / src_w.max(1) as f32;
            let half_v = 0.5 / src_h.max(1) as f32;
            let u0 = (spec.roi_uv[0] + half_u).clamp(0.0, 1.0);
            let v0 = (spec.roi_uv[1] + half_v).clamp(0.0, 1.0);
            let u1 = (spec.roi_uv[0] + spec.roi_uv[2] - half_u).clamp(u0, 1.0);
            let v1 = (spec.roi_uv[1] + spec.roi_uv[3] - half_v).clamp(v0, 1.0);
            let ubo_data = FilterUniformData {
                uv_rect: spec.roi_uv,
                uv_bounds: [u0, v0, u1, v1],
                pass_info: [0.0, 0.0, 0.0, 1.0],
                tap_weights_a: [1.0, 0.0, 0.0, 0.0],
                tap_weights_b: [0.0; 4],
                tap_offsets_a: [0.0; 4],
                tap_offsets_b: [0.0; 4],
                cm: spec.color_matrix,
                shadow_color: [0.0; 4],
                shadow_params: [0.0; 4],
            };
            run_single_tex_pass(
                &ore,
                &pipelines.color_matrix,
                &pipelines.linear_clamp_sampler,
                state,
                &mut ubo_cursor,
                &src_input,
                &out_view,
                final_w,
                final_h,
                out_bw,
                out_bh,
                &ubo_data,
                bg_ctx,
            )?;
        }

        if let Some(view) = pending_canvas_view {
            insert_cached_canvas_view(
                &mut self.view_cache.borrow_mut().sample_views,
                MAX_CACHED_SHARED_CANVAS_VIEWS,
                scene_canvas,
                view,
                bg_ctx.commit_token.cloned(),
            );
        }
        if !self.view_cache.borrow().is_empty() {
            self.ensure_view_sweeper_registered(&ore);
        }
        if state
            .bg_cache
            .borrow()
            .cached_bind_groups
            .iter()
            .any(CachedFilterBgEntry::has_any_weak)
        {
            state.ensure_sweeper_registered(&ore);
        }

        factory.scrub_state_after_ore();
        Ok(Some(FilterPassOutput {
            canvas: out_canvas,
            active_width: final_w,
            active_height: final_h,
        }))
    }
}

/// Computes `(uv_rect, uv_bounds)` for an active top-left sub-rectangle
/// `[0..active_w, 0..active_h]` inside a texture of backing `(backing_w, backing_h)`.
/// `uv_bounds` clamps strictly to `[0.5 / backing, (active - 0.5) / backing]` so
/// bilinear taps never sample outside texel `active - 1`.
#[inline]
fn subrect_uv_and_bounds(
    active_w: u32,
    active_h: u32,
    backing_w: u32,
    backing_h: u32,
) -> ([f32; 4], [f32; 4]) {
    let bw = backing_w.max(1);
    let bh = backing_h.max(1);
    let aw = active_w.max(1).min(bw) as f32;
    let ah = active_h.max(1).min(bh) as f32;
    let bwf = bw as f32;
    let bhf = bh as f32;
    let ext_u = aw / bwf;
    let ext_v = ah / bhf;
    let half_u = 0.5 / bwf;
    let half_v = 0.5 / bhf;
    let u1 = (ext_u - half_u).max(half_u);
    let v1 = (ext_v - half_v).max(half_v);
    ([0.0, 0.0, ext_u, ext_v], [half_u, half_v, u1, v1])
}

fn resolve_filter_canvas_input(
    ore: &OreContextHandle,
    view_cache: &Rc<RefCell<SharedCanvasViewCache>>,
    canvas: &RenderCanvasHandle,
    bg_ctx: FilterBgCacheCtx<'_>,
    err_msg: &str,
) -> Result<(FilterTexInput, Option<AnyResourceHandle>), String> {
    if bg_ctx.can_cache_canvas_views
        && let Some(hit) = lookup_cached_canvas_view(
            &mut view_cache.borrow_mut().sample_views,
            canvas,
            bg_ctx.is_recording,
        )
    {
        return Ok((
            FilterTexInput {
                view: hit,
                canvas_weak: Some(Rc::downgrade(canvas)),
                scratch_weak: None,
            },
            None,
        ));
    }
    let wrapped = {
        let mut ctx = ore.borrow_mut();
        wrap_canvas_for_sampling(&mut *ctx, canvas).ok_or_else(|| err_msg.to_owned())?
    };
    let pending = bg_ctx.can_cache_canvas_views.then(|| wrapped.clone());
    Ok((
        FilterTexInput {
            view: wrapped,
            canvas_weak: Some(Rc::downgrade(canvas)),
            scratch_weak: None,
        },
        pending,
    ))
}

/// Executes the iOS-style decimation pyramid + horizontal & vertical separable
/// Gaussian blur (with optional fused 5x4 color matrix on the vertical pass)
/// using targets pre-planned for the frame by [`prepare_filter_targets`].
/// Writes into `dest` (`(view, active_w, active_h, backing_w, backing_h)`) if
/// provided, or into `scratch.ping_b`, returning
/// `(view, scratch_liveness, active_w, active_h, backing_w, backing_h)`.
#[allow(clippy::too_many_arguments)]
fn run_blur_chain(
    ore: &OreContextHandle,
    pipelines: &CompiledFilterPipelines,
    scratch: &FilterScratchPool,
    state: &mut FilterSurfaceState,
    ubo_cursor: &mut usize,
    src_input: &FilterTexInput,
    roi_w: u32,
    roi_h: u32,
    roi_uv: [f32; 4],
    schedule: GaussianTapSchedule,
    fused_cm: Option<ColorMatrix5x4>,
    dest: Option<(&AnyResourceHandle, u32, u32, u32, u32)>,
    bg_ctx: FilterBgCacheCtx<'_>,
) -> Result<(AnyResourceHandle, Option<Weak<()>>, u32, u32, u32, u32), String> {
    let k = schedule.decimation_k as usize;

    // 1. Power-of-2 tent/box decimation pyramid (crops ROI directly on pass 0).
    let mut cur_input = src_input.clone();
    let mut cur_w = roi_w.max(1);
    let mut cur_h = roi_h.max(1);
    let mut cur_uv_rect = roi_uv;

    if k > 0 {
        let target_dims = build_downsample_dims(cur_w, cur_h, k);
        for (level, &(dw, dh)) in target_dims.iter().enumerate() {
            let (dst_view, dst_liveness, dst_bw, dst_bh) = scratch
                .downsample_chain
                .get(level)
                .and_then(ScratchSlot::active)
                .map(|t| (t.view.clone(), Rc::downgrade(&t.liveness), t.width, t.height))
                .ok_or_else(|| "css_filter missing downsample level target".to_owned())?;
            let step_u = 0.5 * cur_uv_rect[2] / cur_w.max(1) as f32;
            let step_v = 0.5 * cur_uv_rect[3] / cur_h.max(1) as f32;
            let u0 = (cur_uv_rect[0] + step_u).clamp(0.0, 1.0);
            let v0 = (cur_uv_rect[1] + step_v).clamp(0.0, 1.0);
            let u1 = (cur_uv_rect[0] + cur_uv_rect[2] - step_u).clamp(u0, 1.0);
            let v1 = (cur_uv_rect[1] + cur_uv_rect[3] - step_v).clamp(v0, 1.0);
            let ubo_data = FilterUniformData {
                uv_rect: cur_uv_rect,
                uv_bounds: [u0, v0, u1, v1],
                pass_info: [step_u, step_v, 0.0, 0.0],
                tap_weights_a: [1.0, 0.0, 0.0, 0.0],
                tap_weights_b: [0.0; 4],
                tap_offsets_a: [0.0; 4],
                tap_offsets_b: [0.0; 4],
                cm: ColorMatrix5x4::IDENTITY,
                shadow_color: [0.0; 4],
                shadow_params: [0.0; 4],
            };
            run_single_tex_pass(
                ore,
                &pipelines.downsample,
                &pipelines.linear_clamp_sampler,
                state,
                ubo_cursor,
                &cur_input,
                &dst_view,
                dw,
                dh,
                dst_bw,
                dst_bh,
                &ubo_data,
                bg_ctx,
            )?;
            cur_input = FilterTexInput::scratch(dst_view, dst_liveness);
            cur_w = dw;
            cur_h = dh;
            let (next_uv_rect, _) = subrect_uv_and_bounds(dw, dh, dst_bw, dst_bh);
            cur_uv_rect = next_uv_rect;
        }
    }

    // 2. Horizontal separable Gaussian pass -> `scratch.ping_a` at active `(cur_w, cur_h)`.
    let (ping_a_view, ping_a_liveness, ping_a_bw, ping_a_bh) = scratch
        .ping_a
        .active()
        .map(|t| (t.view.clone(), Rc::downgrade(&t.liveness), t.width, t.height))
        .ok_or_else(|| "css_filter missing horizontal blur scratch target".to_owned())?;

    let texel_u = cur_uv_rect[2] / cur_w.max(1) as f32;
    let texel_v = cur_uv_rect[3] / cur_h.max(1) as f32;
    let h_u0 = (cur_uv_rect[0] + 0.5 * texel_u).clamp(0.0, 1.0);
    let h_v0 = (cur_uv_rect[1] + 0.5 * texel_v).clamp(0.0, 1.0);
    let h_u1 = (cur_uv_rect[0] + cur_uv_rect[2] - 0.5 * texel_u).clamp(h_u0, 1.0);
    let h_v1 = (cur_uv_rect[1] + cur_uv_rect[3] - 0.5 * texel_v).clamp(h_v0, 1.0);
    let tap_weights_a = [
        schedule.center_weight,
        schedule.pair_weights[0],
        schedule.pair_weights[1],
        schedule.pair_weights[2],
    ];
    let tap_weights_b = [schedule.pair_weights[3], schedule.pair_weights[4], 0.0, 0.0];
    let tap_offsets_a = [
        schedule.pair_offsets[0],
        schedule.pair_offsets[1],
        schedule.pair_offsets[2],
        schedule.pair_offsets[3],
    ];
    let tap_offsets_b = [schedule.pair_offsets[4], 0.0, 0.0, 0.0];

    let h_ubo = FilterUniformData {
        uv_rect: cur_uv_rect,
        uv_bounds: [h_u0, h_v0, h_u1, h_v1],
        pass_info: [texel_u, 0.0, schedule.pair_count as f32, 0.0],
        tap_weights_a,
        tap_weights_b,
        tap_offsets_a,
        tap_offsets_b,
        cm: ColorMatrix5x4::IDENTITY,
        shadow_color: [0.0; 4],
        shadow_params: [0.0; 4],
    };
    run_single_tex_pass(
        ore,
        &pipelines.gaussian,
        &pipelines.linear_clamp_sampler,
        state,
        ubo_cursor,
        &cur_input,
        &ping_a_view,
        cur_w,
        cur_h,
        ping_a_bw,
        ping_a_bh,
        &h_ubo,
        bg_ctx,
    )?;

    // 3. Vertical separable Gaussian pass (with optional fused 5x4 color matrix) -> final view.
    let (final_view, final_liveness, final_aw, final_ah, final_bw, final_bh) =
        if let Some((dst, aw, ah, bw, bh)) = dest {
            (dst.clone(), None, aw, ah, bw, bh)
        } else {
            scratch
                .ping_b
                .active()
                .map(|t| {
                    (
                        t.view.clone(),
                        Some(Rc::downgrade(&t.liveness)),
                        cur_w,
                        cur_h,
                        t.width,
                        t.height,
                    )
                })
                .ok_or_else(|| "css_filter missing vertical blur scratch target".to_owned())?
        };

    let (ping_a_uv_rect, ping_a_uv_bounds) =
        subrect_uv_and_bounds(cur_w, cur_h, ping_a_bw, ping_a_bh);
    let v_texel_v = 1.0 / ping_a_bh.max(1) as f32;
    let v_ubo = FilterUniformData {
        uv_rect: ping_a_uv_rect,
        uv_bounds: ping_a_uv_bounds,
        pass_info: [
            0.0,
            v_texel_v,
            schedule.pair_count as f32,
            if fused_cm.is_some() { 1.0 } else { 0.0 },
        ],
        tap_weights_a,
        tap_weights_b,
        tap_offsets_a,
        tap_offsets_b,
        cm: fused_cm.unwrap_or(ColorMatrix5x4::IDENTITY),
        shadow_color: [0.0; 4],
        shadow_params: [0.0; 4],
    };
    let ping_a_input = FilterTexInput::scratch(ping_a_view, ping_a_liveness);
    run_single_tex_pass(
        ore,
        &pipelines.gaussian,
        &pipelines.linear_clamp_sampler,
        state,
        ubo_cursor,
        &ping_a_input,
        &final_view,
        final_aw,
        final_ah,
        final_bw,
        final_bh,
        &v_ubo,
        bg_ctx,
    )?;

    Ok((
        final_view,
        final_liveness,
        final_aw,
        final_ah,
        final_bw,
        final_bh,
    ))
}

#[allow(clippy::too_many_arguments)]
fn run_filter_tex_pass(
    ore: &OreContextHandle,
    pass_pipe: &CompiledPassPipeline,
    sampler: &AnyResourceHandle,
    state: &mut FilterSurfaceState,
    ubo_cursor: &mut usize,
    src_input: &FilterTexInput,
    aux_input: Option<&FilterTexInput>,
    dst_view: &AnyResourceHandle,
    dst_active_w: u32,
    dst_active_h: u32,
    dst_backing_w: u32,
    dst_backing_h: u32,
    ubo_data: &FilterUniformData,
    bg_ctx: FilterBgCacheCtx<'_>,
) -> Result<(), String> {
    let bytes = ubo_data.to_bytes();
    let uses_canvas =
        src_input.canvas_weak.is_some() || aux_input.is_some_and(|a| a.canvas_weak.is_some());
    let entry_cacheable = bg_ctx.can_cache_bg && (!uses_canvas || bg_ctx.can_cache_canvas_views);
    let mut pending_entry: Option<CachedFilterBgEntry> = None;

    let bind_group = {
        let mut ctx = ore.borrow_mut();
        let (ubo, allocated_ubo) = next_ubo(&mut *ctx, state, ubo_cursor, &bytes)?;
        if allocated_ubo && bg_ctx.is_recording {
            state.resources_commit_token = bg_ctx.commit_token.cloned();
        }
        let bg_key = CachedFilterBgKey {
            layout: ore_resource_key(&pass_pipe.layout),
            ubo: ore_resource_key(&ubo),
            src_view: ore_resource_key(&src_input.view),
            aux_view: aux_input.map(|a| ore_resource_key(&a.view)),
            sampler: ore_resource_key(sampler),
        };
        let cached_bg = if entry_cacheable {
            let mut bg_cache = state.bg_cache.borrow_mut();
            if let Some(pos) = bg_cache
                .cached_bind_groups
                .iter()
                .position(|e| e.key == bg_key)
            {
                if pos != 0 {
                    bg_cache.cached_bind_groups[..=pos].rotate_right(1);
                }
                Some(bg_cache.cached_bind_groups[0].bind_group.clone())
            } else {
                None
            }
        } else {
            None
        };
        if let Some(bg) = cached_bg {
            bg
        } else {
            let ubo_entries = [UBOEntry {
                slot: 0,
                buffer: Some(&ubo),
                offset: 0,
                size: 0,
            }];
            let (tex_entries, samp_entries, count, label, err_ctx) = if let Some(aux) = aux_input {
                (
                    [
                        TexEntry {
                            slot: 1,
                            view: Some(&src_input.view),
                        },
                        TexEntry {
                            slot: 2,
                            view: Some(&aux.view),
                        },
                    ],
                    [
                        SampEntry {
                            slot: 3,
                            sampler: Some(sampler),
                        },
                        SampEntry {
                            slot: 4,
                            sampler: Some(sampler),
                        },
                    ],
                    2usize,
                    "nux.css_filter.bg2",
                    "css_filter 2-tex bind group",
                )
            } else {
                (
                    [
                        TexEntry {
                            slot: 1,
                            view: Some(&src_input.view),
                        },
                        TexEntry {
                            slot: 2,
                            view: None,
                        },
                    ],
                    [
                        SampEntry {
                            slot: 3,
                            sampler: Some(sampler),
                        },
                        SampEntry {
                            slot: 4,
                            sampler: None,
                        },
                    ],
                    1usize,
                    "nux.css_filter.bg1",
                    "css_filter bind group",
                )
            };
            let bg = make_ore_bind_group(
                &mut *ctx,
                &pass_pipe.layout,
                &ubo_entries,
                &tex_entries[..count],
                &samp_entries[..count],
                label,
                err_ctx,
            )?;
            if entry_cacheable {
                pending_entry = Some(CachedFilterBgEntry {
                    key: bg_key,
                    bind_group: bg.clone(),
                    _wrapped_views: [
                        src_input.canvas_weak.is_some().then(|| src_input.view.clone()),
                        aux_input.and_then(|a| a.canvas_weak.is_some().then(|| a.view.clone())),
                    ],
                    canvas_weaks: [
                        src_input.canvas_weak.clone(),
                        aux_input.and_then(|a| a.canvas_weak.clone()),
                    ],
                    scratch_weaks: [
                        src_input.scratch_weak.clone(),
                        aux_input.and_then(|a| a.scratch_weak.clone()),
                    ],
                    commit_token: bg_ctx.commit_token.cloned(),
                });
            }
            bg
        }
    };
    issue_fullscreen_triangle(
        ore,
        &pass_pipe.pipeline,
        &bind_group,
        dst_view,
        dst_active_w,
        dst_active_h,
        dst_backing_w,
        dst_backing_h,
    )?;
    if let Some(entry) = pending_entry {
        if entry.has_any_weak() {
            state.ensure_sweeper_registered(ore);
        }
        let mut bg_cache = state.bg_cache.borrow_mut();
        if let Some(pos) = bg_cache
            .cached_bind_groups
            .iter()
            .position(|e| e.key == entry.key)
        {
            bg_cache.cached_bind_groups.remove(pos);
        }
        while bg_cache.cached_bind_groups.len() >= MAX_CACHED_FILTER_BGS {
            bg_cache.cached_bind_groups.pop();
        }
        bg_cache.cached_bind_groups.insert(0, entry);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_single_tex_pass(
    ore: &OreContextHandle,
    pass_pipe: &CompiledPassPipeline,
    sampler: &AnyResourceHandle,
    state: &mut FilterSurfaceState,
    ubo_cursor: &mut usize,
    src_input: &FilterTexInput,
    dst_view: &AnyResourceHandle,
    dst_active_w: u32,
    dst_active_h: u32,
    dst_backing_w: u32,
    dst_backing_h: u32,
    ubo_data: &FilterUniformData,
    bg_ctx: FilterBgCacheCtx<'_>,
) -> Result<(), String> {
    run_filter_tex_pass(
        ore,
        pass_pipe,
        sampler,
        state,
        ubo_cursor,
        src_input,
        None,
        dst_view,
        dst_active_w,
        dst_active_h,
        dst_backing_w,
        dst_backing_h,
        ubo_data,
        bg_ctx,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_two_tex_pass(
    ore: &OreContextHandle,
    pass_pipe: &CompiledPassPipeline,
    sampler: &AnyResourceHandle,
    state: &mut FilterSurfaceState,
    ubo_cursor: &mut usize,
    src_input: &FilterTexInput,
    aux_input: &FilterTexInput,
    dst_view: &AnyResourceHandle,
    dst_active_w: u32,
    dst_active_h: u32,
    dst_backing_w: u32,
    dst_backing_h: u32,
    ubo_data: &FilterUniformData,
    bg_ctx: FilterBgCacheCtx<'_>,
) -> Result<(), String> {
    run_filter_tex_pass(
        ore,
        pass_pipe,
        sampler,
        state,
        ubo_cursor,
        src_input,
        Some(aux_input),
        dst_view,
        dst_active_w,
        dst_active_h,
        dst_backing_w,
        dst_backing_h,
        ubo_data,
        bg_ctx,
    )
}

#[allow(clippy::too_many_arguments)]
fn issue_fullscreen_triangle(
    ore: &OreContextHandle,
    pipeline: &AnyResourceHandle,
    bind_group: &AnyResourceHandle,
    dst_view: &AnyResourceHandle,
    active_w: u32,
    active_h: u32,
    backing_w: u32,
    backing_h: u32,
) -> Result<(), String> {
    let mut desc = RenderPassDesc {
        colorCount: 1,
        depthStencil: DepthStencilAttachment::default(),
        label: Some(FILTER_LABEL),
        ..RenderPassDesc::default()
    };
    desc.colorAttachments[0] = ColorAttachment {
        view: Some(dst_view),
        resolveTarget: None,
        loadOp: LoadOp::clear,
        storeOp: StoreOp::store,
        clearColor: ClearColor {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        },
    };
    let mut pass = beginRecordedRenderPass(ore.clone(), &desc).ok_or_else(|| {
        format!(
            "css_filter render pass failed: {}",
            ore.borrow().lastError()
        )
    })?;
    let act_w = active_w.max(1).min(backing_w.max(1));
    let act_h = active_h.max(1).min(backing_h.max(1));
    if act_w < backing_w || act_h < backing_h {
        pass.setViewport(0.0, 0.0, act_w as f32, act_h as f32, 0.0, 1.0);
        pass.setScissorRect(0, 0, act_w, act_h);
    }
    pass.setPipeline(Some(pipeline));
    pass.setBindGroup(0, Some(bind_group), None, 0);
    pass.draw(3, 1, 0, 0);
    pass.finish();
    Ok(())
}

fn next_ubo(
    ctx: &mut dyn ContextApi,
    state: &mut FilterSurfaceState,
    cursor: &mut usize,
    bytes: &[u8; FILTER_UBO_BYTE_SIZE],
) -> Result<(AnyResourceHandle, bool), String> {
    let idx = *cursor;
    *cursor = idx.saturating_add(1);
    let prev_len = state.ubos.len();
    let zero = [0u8; FILTER_UBO_BYTE_SIZE];
    ensure_ubo_pool(
        ctx,
        &mut state.ubos,
        idx + 1,
        &zero,
        "nux.css_filter.ubo",
        "css_filter UBO create",
    )?;
    let allocated = state.ubos.len() > prev_len;
    let buf = state.ubos[idx].clone();
    let _ = buf.update(bytes, FILTER_UBO_BYTE_SIZE as u32, 0);
    Ok((buf, allocated))
}

#[inline]
fn rgba_bytes(width: u32, height: u32) -> u64 {
    u64::from(width.max(1))
        .saturating_mul(u64::from(height.max(1)))
        .saturating_mul(4)
}

fn build_downsample_dims(src_w: u32, src_h: u32, levels: usize) -> Vec<(u32, u32)> {
    let mut dims = Vec::with_capacity(levels);
    let mut w = src_w.max(1);
    let mut h = src_h.max(1);
    for _ in 0..levels {
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        dims.push((w, h));
    }
    dims
}

fn exact_filter_retained_bytes(
    output_req: (u32, u32),
    shadow_tmp_req: Option<(u32, u32)>,
    downsample_reqs: &[(u32, u32)],
    ping_a_req: Option<(u32, u32)>,
    ping_b_req: Option<(u32, u32)>,
) -> u64 {
    let mut total = rgba_bytes(output_req.0, output_req.1);
    if let Some((w, h)) = shadow_tmp_req {
        total = total.saturating_add(rgba_bytes(w, h));
    }
    for &(w, h) in downsample_reqs {
        total = total.saturating_add(rgba_bytes(w, h));
    }
    if let Some((w, h)) = ping_a_req {
        total = total.saturating_add(rgba_bytes(w, h));
    }
    if let Some((w, h)) = ping_b_req {
        total = total.saturating_add(rgba_bytes(w, h));
    }
    total
}

/// Estimates exact unpadded RGBA8 GPU target bytes retained by [`FilterGpuCache`]
/// for an element `filter:` at active dimensions `(src_w, src_h)` (excluding the
/// caller's source capture canvas).
pub fn estimate_element_filter_retained_bytes(
    src_w: u32,
    src_h: u32,
    spec: &CssFilterSpec,
) -> u64 {
    if !spec.is_active() || src_w == 0 || src_h == 0 {
        return 0;
    }
    let has_blur = spec.blur_px.is_finite() && spec.blur_px > 0.01;
    let shadow = spec.drop_shadow.filter(|s| s.is_active());
    let shadow_sched = shadow
        .filter(|s| s.blur_px.is_finite() && s.blur_px > 0.01)
        .map(|s| plan_gaussian_schedule(s.blur_px, spec.min_decimation_k));
    let elem_sched = has_blur.then(|| plan_gaussian_schedule(spec.blur_px, spec.min_decimation_k));
    let max_downsample_k = shadow_sched
        .map_or(0, |s| s.decimation_k as usize)
        .max(elem_sched.map_or(0, |s| s.decimation_k as usize));
    let downsample_reqs = build_downsample_dims(src_w, src_h, max_downsample_k);
    let work_dims_for = |sched: GaussianTapSchedule| -> (u32, u32) {
        if sched.decimation_k == 0 {
            (src_w, src_h)
        } else {
            downsample_reqs
                .get((sched.decimation_k as usize).saturating_sub(1))
                .copied()
                .unwrap_or((1, 1))
        }
    };
    let shadow_work = shadow_sched.map(work_dims_for);
    let elem_work = elem_sched.map(work_dims_for);
    let ping_a_req = match (shadow_work, elem_work) {
        (Some((sw, sh)), Some((ew, eh))) => Some((sw.max(ew), sh.max(eh))),
        (Some(d), None) | (None, Some(d)) => Some(d),
        (None, None) => None,
    };
    let shadow_tmp_req = (shadow.is_some() && has_blur).then_some((src_w, src_h));
    exact_filter_retained_bytes(
        (src_w, src_h),
        shadow_tmp_req,
        &downsample_reqs,
        ping_a_req,
        shadow_work,
    )
}

#[inline]
fn planned_backing_bytes(
    prev: Option<(u32, u32, u32, u32, u16)>,
    decision: BucketedTargetDecision,
) -> u64 {
    match decision {
        BucketedTargetDecision::Reuse { .. } => {
            prev.map_or(0, |(bw, bh, _, _, _)| rgba_bytes(bw, bh))
        }
        BucketedTargetDecision::Allocate {
            backing_w,
            backing_h,
        } => rgba_bytes(backing_w, backing_h),
    }
}

struct PreparedFilterOutput {
    out_view: AnyResourceHandle,
    out_canvas: RenderCanvasHandle,
    out_bw: u32,
    out_bh: u32,
    allocated_surface_resource: bool,
}

/// Plans and ensures all output and shared intermediate scratch GPU targets for
/// one filter invocation while strictly enforcing `retained_budget` across
/// actual backing sizes, leasing transient outputs from `output_pool` when
/// `!retain_output` and sharing intermediate scratch across all filters on
/// [`FilterGpuCache`].
#[allow(clippy::too_many_arguments)]
fn prepare_filter_targets<'p>(
    factory: &mut dyn Factory,
    ore: &OreContextHandle,
    scratch: &mut FilterScratchPool,
    view_cache: &Rc<RefCell<SharedCanvasViewCache>>,
    view_sweeper_registry: &mut Option<Weak<RefCell<SharedCanvasBindGroupRegistry>>>,
    state: &mut FilterSurfaceState,
    output_req: (u32, u32),
    shadow_tmp_req: Option<(u32, u32)>,
    downsample_reqs: &[(u32, u32)],
    ping_a_req: Option<(u32, u32)>,
    ping_b_req: Option<(u32, u32)>,
    format: TextureFormat,
    max_dim: u32,
    retained_budget: u64,
    bg_ctx: FilterBgCacheCtx<'_>,
    mut output_pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    retain_output: bool,
) -> Result<PreparedFilterOutput, String> {
    scratch.ensure_ore(ore, format);
    scratch.prune_abandoned(bg_ctx.is_recording, bg_ctx.commit_token, ore);

    // In standalone (unmanaged) mode, reclaim unused scratch slots immediately
    // when blur/drop-shadow disables or decimation depth drops. In scene-managed
    // mode (`FilterGpuCache::begin_frame`), preserve sibling scratch slots across
    // calls in the same frame and only trim unused-this-frame slots on budget pressure.
    if !scratch.managed_frames {
        let mut retired = Vec::new();
        while scratch.downsample_chain.len() > downsample_reqs.len() {
            if let Some(mut old) = scratch.downsample_chain.pop() {
                old.drain_into(&mut retired);
            }
        }
        if shadow_tmp_req.is_none() {
            scratch.shadow_tmp.drain_into(&mut retired);
        }
        if ping_a_req.is_none() {
            scratch.ping_a.drain_into(&mut retired);
        }
        if ping_b_req.is_none() {
            scratch.ping_b.drain_into(&mut retired);
        }
        retire_scratch_entries(Some(ore), retired);
    }

    let managed = scratch.managed_frames;
    let now_frame = scratch.frame_counter;
    let shadow_lane = shadow_tmp_req.map(|(w, h)| scratch.shadow_tmp.choose_lane(w, h));
    let mut ds_lanes = Vec::with_capacity(downsample_reqs.len());
    for (level, &(w, h)) in downsample_reqs.iter().enumerate() {
        let lane = scratch
            .downsample_chain
            .get(level)
            .map_or(0u8, |slot| slot.choose_lane(w, h));
        ds_lanes.push(lane);
    }
    let ping_a_lane = ping_a_req.map(|(w, h)| scratch.ping_a.choose_lane(w, h));
    let ping_b_lane = ping_b_req.map(|(w, h)| scratch.ping_b.choose_lane(w, h));

    let scratch_prev = |slot: Option<&ScratchTex>| {
        slot.map(|s| {
            (
                s.width,
                s.height,
                s.active_width,
                s.active_height,
                s.shrink_streak,
            )
        })
    };
    let shadow_prev = shadow_lane.and_then(|l| scratch_prev(scratch.shadow_tmp.lane(l)));
    let ping_a_prev = ping_a_lane.and_then(|l| scratch_prev(scratch.ping_a.lane(l)));
    let ping_b_prev = ping_b_lane.and_then(|l| scratch_prev(scratch.ping_b.lane(l)));

    let plan_scratch_slot = |slot: Option<&ScratchTex>,
                             w: u32,
                             h: u32,
                             policy: Option<CapacityReusePolicy>| {
        let req_w = w.max(1);
        let req_h = h.max(1);
        let prev = scratch_prev(slot);
        if managed
            && let Some(s) = slot
            && policy.is_some()
        {
            if s.width >= req_w && s.height >= req_h {
                // Never shrink mid-frame in managed mode; `begin_frame` handles
                // shrinking against the full-frame high-water mark.
                return BucketedTargetDecision::Reuse {
                    new_shrink_streak: s.shrink_streak,
                };
            }
            if !is_union_aspect_compatible(s.width, s.height, req_w, req_h) {
                // Opposing aspect ratios (e.g. 3000x32 vs 32x3000): allocate exact
                // requested dimensions instead of inflating into an oversized union.
                return BucketedTargetDecision::Allocate {
                    backing_w: req_w,
                    backing_h: req_h,
                };
            }
            if s.created_frame == now_frame {
                // Same-frame sibling growth (cold Frame 0 high-water discovery):
                // cover both earlier and current siblings at exact union bounds
                // without speculative growth padding or 60-frame settle churn.
                let union_w = req_w.max(s.width).min(max_dim.max(req_w));
                let union_h = req_h.max(s.height).min(max_dim.max(req_h));
                if rgba_bytes(union_w, union_h) <= retained_budget {
                    return BucketedTargetDecision::Allocate {
                        backing_w: union_w,
                        backing_h: union_h,
                    };
                }
            }
        }
        plan_bucketed_target(prev, req_w, req_h, max_dim, retained_budget, policy)
    };

    let use_transient_output = !retain_output && output_pool.is_some();
    let output_prev = if use_transient_output {
        None
    } else {
        state.output.as_ref().map(|t| {
            (
                t.width,
                t.height,
                t.active_width,
                t.active_height,
                t.shrink_streak,
            )
        })
    };

    let plan_set = |policy: Option<CapacityReusePolicy>| {
        let out_dec = if use_transient_output {
            BucketedTargetDecision::Allocate {
                backing_w: output_req.0.max(1),
                backing_h: output_req.1.max(1),
            }
        } else {
            plan_bucketed_target(
                output_prev,
                output_req.0,
                output_req.1,
                max_dim,
                retained_budget,
                policy,
            )
        };
        let mut total_bytes = planned_backing_bytes(output_prev, out_dec);

        let shadow_dec = shadow_tmp_req.zip(shadow_lane).map(|((w, h), lane)| {
            let d = plan_scratch_slot(scratch.shadow_tmp.lane(lane), w, h, policy);
            total_bytes = total_bytes.saturating_add(planned_backing_bytes(shadow_prev, d));
            d
        });

        let mut ds_decs = Vec::with_capacity(downsample_reqs.len());
        for (level, (&(w, h), &lane)) in downsample_reqs.iter().zip(ds_lanes.iter()).enumerate() {
            let slot = scratch
                .downsample_chain
                .get(level)
                .and_then(|s| s.lane(lane));
            let prev = scratch_prev(slot);
            let d = plan_scratch_slot(slot, w, h, policy);
            total_bytes = total_bytes.saturating_add(planned_backing_bytes(prev, d));
            ds_decs.push(d);
        }

        let ping_a_dec = ping_a_req.zip(ping_a_lane).map(|((w, h), lane)| {
            let d = plan_scratch_slot(scratch.ping_a.lane(lane), w, h, policy);
            total_bytes = total_bytes.saturating_add(planned_backing_bytes(ping_a_prev, d));
            d
        });

        let ping_b_dec = ping_b_req.zip(ping_b_lane).map(|((w, h), lane)| {
            let d = plan_scratch_slot(scratch.ping_b.lane(lane), w, h, policy);
            total_bytes = total_bytes.saturating_add(planned_backing_bytes(ping_b_prev, d));
            d
        });

        (out_dec, shadow_dec, ds_decs, ping_a_dec, ping_b_dec, total_bytes)
    };

    let protected_sibling_scratch_bytes =
        scratch.non_evictable_unneeded_bytes(shadow_lane, &ds_lanes, ping_a_lane, ping_b_lane);
    let mut plan = plan_set(Some(CapacityReusePolicy::FILTER_TARGET));
    if plan.5.saturating_add(protected_sibling_scratch_bytes) > retained_budget {
        // Bucketed headroom or oversized reused backings plus non-evictable live
        // sibling scratch would push live GPU memory over the unified 64 MiB
        // budget; fall back cleanly to exact sizes before allocating scratch.
        plan = plan_set(None);
    }
    let (out_dec, shadow_dec, ds_decs, ping_a_dec, ping_b_dec, planned_total_bytes) = plan;
    let total_with_protected = planned_total_bytes.saturating_add(protected_sibling_scratch_bytes);
    if total_with_protected > retained_budget {
        let exact_output_bytes = rgba_bytes(output_req.0, output_req.1);
        let required_scratch_bytes = total_with_protected.saturating_sub(exact_output_bytes);
        return Err(format!(
            "css_filter output ({exact_output_bytes} bytes) + live scratch ({required_scratch_bytes} bytes) exceeds {retained_budget} byte budget"
        ));
    }

    if managed {
        let max_unneeded_bytes = retained_budget.saturating_sub(planned_total_bytes);
        scratch.trim_unneeded_this_frame_for_budget(
            ore,
            max_unneeded_bytes,
            shadow_lane,
            &ds_lanes,
            ping_a_lane,
            ping_b_lane,
        );
    }

    // Prepare shared intermediate scratch slots first, ALWAYS retiring any
    // replaced scratch textures in strict BG -> View -> Texture order (even if
    // a later scratch allocation fails).
    let now_frame = scratch.frame_counter;
    let commit_token_owned = bg_ctx.commit_token.cloned();
    let mut retired_scratch = Vec::new();
    let scratch_res: Result<(), String> = (|| {
        let mut ctx = ore.borrow_mut();
        if let (Some((w, h)), Some(lane), Some(dec)) = (shadow_tmp_req, shadow_lane, shadow_dec) {
            apply_scratch_decision(
                &mut *ctx,
                scratch.shadow_tmp.lane_mut(lane),
                w,
                h,
                dec,
                format,
                now_frame,
                commit_token_owned.as_ref(),
                &mut retired_scratch,
            )?;
            scratch.shadow_tmp.active_lane = lane;
        }
        if scratch.downsample_chain.len() < downsample_reqs.len() {
            scratch
                .downsample_chain
                .resize_with(downsample_reqs.len(), ScratchSlot::default);
        }
        for (level, ((&(w, h), &lane), &dec)) in downsample_reqs
            .iter()
            .zip(ds_lanes.iter())
            .zip(ds_decs.iter())
            .enumerate()
        {
            apply_scratch_decision(
                &mut *ctx,
                scratch.downsample_chain[level].lane_mut(lane),
                w,
                h,
                dec,
                format,
                now_frame,
                commit_token_owned.as_ref(),
                &mut retired_scratch,
            )?;
            scratch.downsample_chain[level].active_lane = lane;
        }
        if let (Some((w, h)), Some(lane), Some(dec)) = (ping_a_req, ping_a_lane, ping_a_dec) {
            apply_scratch_decision(
                &mut *ctx,
                scratch.ping_a.lane_mut(lane),
                w,
                h,
                dec,
                format,
                now_frame,
                commit_token_owned.as_ref(),
                &mut retired_scratch,
            )?;
            scratch.ping_a.active_lane = lane;
        }
        if let (Some((w, h)), Some(lane), Some(dec)) = (ping_b_req, ping_b_lane, ping_b_dec) {
            apply_scratch_decision(
                &mut *ctx,
                scratch.ping_b.lane_mut(lane),
                w,
                h,
                dec,
                format,
                now_frame,
                commit_token_owned.as_ref(),
                &mut retired_scratch,
            )?;
            scratch.ping_b.active_lane = lane;
        }
        Ok(())
    })();
    retire_scratch_entries(Some(ore), retired_scratch);
    scratch_res?;

    // Compute remaining output allowance from ALL live scratch retained after
    // trimming (including idle/unneeded scratch from earlier siblings) so total
    // live backings never exceed `retained_budget`.
    let live_scratch_bytes = scratch.retained_bytes();
    let output_budget = retained_budget.saturating_sub(live_scratch_bytes);
    let exact_output_bytes = rgba_bytes(output_req.0, output_req.1);
    if exact_output_bytes > output_budget {
        return Err(format!(
            "css_filter output ({exact_output_bytes} bytes) + live scratch ({live_scratch_bytes} bytes) exceeds {retained_budget} byte budget"
        ));
    }

    // Prepare output target: lease transient output from `output_pool` when
    // `!retain_output`, falling back cleanly to `state.output` if pool is full
    // mid-frame or unavailable.
    if use_transient_output
        && let Some(pool) = output_pool.as_deref_mut()
        && let Some(host) = factory.canvas_content_host()
        && let Some((canvas, out_bw, out_bh)) = pool.acquire_bucketed_canvas(
            &mut *host.borrow_mut(),
            output_req.0,
            output_req.1,
            max_dim,
            output_budget,
        )
    {
        if let Some(old) = state.output.take() {
            recycle_retained_target(old, Some(pool));
        }
        let out_view = match resolve_cached_canvas_color_view(
            factory,
            ore,
            view_cache,
            view_sweeper_registry,
            &canvas,
            bg_ctx.is_recording,
            bg_ctx.can_cache_canvas_views,
            bg_ctx.commit_token,
            "css_filter pooled output canvas could not be wrapped",
        ) {
            Ok(v) => v,
            Err(e) => {
                pool.release_unused_canvas(&canvas);
                return Err(e);
            }
        };
        return Ok(PreparedFilterOutput {
            out_view,
            out_canvas: canvas,
            out_bw,
            out_bh,
            allocated_surface_resource: false,
        });
    }

    // Retained output path (static leaf-image cache, direct non-pooled callers,
    // or pool-exhausted fallback).
    let fallback_out_dec = if use_transient_output {
        let cur_prev = state.output.as_ref().map(|t| {
            (
                t.width,
                t.height,
                t.active_width,
                t.active_height,
                t.shrink_streak,
            )
        });
        plan_bucketed_target(
            cur_prev,
            output_req.0,
            output_req.1,
            max_dim,
            output_budget,
            Some(CapacityReusePolicy::FILTER_TARGET),
        )
    } else if planned_backing_bytes(output_prev, out_dec) > output_budget {
        plan_bucketed_target(
            output_prev,
            output_req.0,
            output_req.1,
            max_dim,
            output_budget,
            None,
        )
    } else {
        out_dec
    };
    let allocated_surface_resource = apply_retained_target_decision_with_pool(
        factory,
        ore,
        &mut state.output,
        output_req.0,
        output_req.1,
        fallback_out_dec,
        output_pool,
    )?;
    let out_target = state
        .output
        .as_ref()
        .ok_or_else(|| "css_filter output target missing".to_owned())?;
    Ok(PreparedFilterOutput {
        out_view: out_target.view.clone(),
        out_canvas: out_target.canvas.clone(),
        out_bw: out_target.width,
        out_bh: out_target.height,
        allocated_surface_resource,
    })
}

#[allow(clippy::too_many_arguments)]
fn apply_scratch_decision(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<ScratchTex>,
    width: u32,
    height: u32,
    decision: BucketedTargetDecision,
    format: TextureFormat,
    now_frame: u64,
    commit_token: Option<&Arc<DeferredFrameCommitToken>>,
    retired: &mut Vec<ScratchTex>,
) -> Result<bool, String> {
    let req_w = width.max(1);
    let req_h = height.max(1);
    match decision {
        BucketedTargetDecision::Reuse { new_shrink_streak } => {
            if let Some(s) = slot.as_mut() {
                s.active_width = req_w;
                s.active_height = req_h;
                s.shrink_streak = new_shrink_streak;
                s.used_this_frame = true;
                s.last_used_frame = now_frame;
                s.frame_max_w = s.frame_max_w.max(req_w);
                s.frame_max_h = s.frame_max_h.max(req_h);
                return Ok(false);
            }
        }
        BucketedTargetDecision::Allocate {
            backing_w,
            backing_h,
        } => {
            let tex = match make_scratch_tex(
                ctx,
                backing_w,
                backing_h,
                req_w,
                req_h,
                format,
                now_frame,
                commit_token.cloned(),
            ) {
                Ok(t) => t,
                Err(_) if backing_w != req_w || backing_h != req_h => make_scratch_tex(
                    ctx,
                    req_w,
                    req_h,
                    req_w,
                    req_h,
                    format,
                    now_frame,
                    commit_token.cloned(),
                )?,
                Err(e) => return Err(e),
            };
            if let Some(old) = slot.replace(tex) {
                retired.push(old);
            }
            return Ok(true);
        }
    }
    Err("css_filter scratch reuse missed existing slot".to_owned())
}

#[allow(clippy::too_many_arguments)]
fn make_scratch_tex(
    ctx: &mut dyn ContextApi,
    backing_w: u32,
    backing_h: u32,
    active_w: u32,
    active_h: u32,
    format: TextureFormat,
    now_frame: u64,
    commit_token: Option<Arc<DeferredFrameCommitToken>>,
) -> Result<ScratchTex, String> {
    let bw = backing_w.max(1);
    let bh = backing_h.max(1);
    let aw = active_w.max(1).min(bw);
    let ah = active_h.max(1).min(bh);
    let (tex, view) = make_render_target_texture_and_view(
        ctx,
        bw,
        bh,
        format,
        1,
        TextureAspect::all,
        false,
        "nux.css_filter.scratch",
        "css_filter scratch texture",
        "css_filter scratch view",
    )?;
    Ok(ScratchTex {
        liveness: Rc::new(()),
        view,
        _texture: tex,
        width: bw,
        height: bh,
        active_width: aw,
        active_height: ah,
        prev_frame_max_w: aw,
        prev_frame_max_h: ah,
        shrink_streak: 0,
        frame_max_w: aw,
        frame_max_h: ah,
        used_this_frame: true,
        created_frame: now_frame,
        last_used_frame: now_frame,
        commit_token,
    })
}

fn compile_filter_pipelines(
    ore: &OreContextHandle,
    ore_key: (usize, TextureFormat),
    profile: GpuCanvasShaderProfile,
    format: TextureFormat,
) -> Result<CompiledFilterPipelines, String> {
    let artifact = decode_builtin_filter_artifact(builtin_css_filter_rstb(), profile)?;
    let shader = {
        let mut ctx = ore.borrow_mut();
        ExactGpuCanvasShaderOccurrence::compile(&mut *ctx, profile, &artifact, Rc::new(()))
            .map_err(|e| format!("css_filter shader compile failed: {e}"))?
    };

    let pick_entry = |stage: GpuCanvasShaderStage,
                      canonical: &str|
     -> Result<(AnyResourceHandle, String), String> {
        let entry = shader
            .entries()
            .iter()
            .find(|e| e.stage == stage && e.logical_entry_point == canonical)
            .ok_or_else(|| format!("css_filter shader missing {stage:?} entry '{canonical}'"))?;
        let sel = GpuCanvasShaderEntrySelection {
            logical_entry_point: entry.logical_entry_point.clone(),
            physical_entry_point: entry.physical_entry_point.clone(),
        };
        let (module, resolved) = shader
            .module_for(stage, Some(&sel))
            .map_err(|e| format!("css_filter entry lookup '{canonical}' failed: {e}"))?;
        Ok((module.clone(), resolved.physical_entry_point.clone()))
    };

    let (vs_mod, vs_entry) = pick_entry(GpuCanvasShaderStage::Vertex, "vs_main")?;
    let (fs_down_mod, fs_down_entry) = pick_entry(GpuCanvasShaderStage::Fragment, "fs_downsample")?;
    let (fs_gauss_mod, fs_gauss_entry) = pick_entry(GpuCanvasShaderStage::Fragment, "fs_gaussian")?;
    let (fs_cm_mod, fs_cm_entry) = pick_entry(GpuCanvasShaderStage::Fragment, "fs_color_matrix")?;
    let (fs_ds_mod, fs_ds_entry) = pick_entry(GpuCanvasShaderStage::Fragment, "fs_drop_shadow")?;

    let mut ctx = ore.borrow_mut();
    let build_pass = |ctx: &mut dyn ContextApi,
                      fs_mod: &AnyResourceHandle,
                      fs_entry: &str,
                      label: &'static str|
     -> Result<CompiledPassPipeline, String> {
        let bmap = bindingMapForEntries(
            vs_mod.shaderModuleBase(),
            Some(vs_entry.as_str()),
            fs_mod.shaderModuleBase(),
            Some(fs_entry),
        );
        let layout = makeBindGroupLayoutFromBindingMap(
            ctx,
            &bmap,
            0,
            &[],
            vs_mod.shaderModuleBase(),
            fs_mod.shaderModuleBase(),
            Some(vs_entry.as_str()),
            Some(fs_entry),
        )
        .ok_or_else(|| format!("css_filter missing Group 0 layout for {label}"))?;
        let layout_refs = [Some(&layout)];
        let mut desc = PipelineDesc {
            vertexModule: Some(&vs_mod),
            vertexEntryPoint: Some(vs_entry.as_str()),
            fragmentModule: Some(fs_mod),
            fragmentEntryPoint: Some(fs_entry),
            vertexBuffers: None,
            vertexBufferCount: 0,
            bindGroupLayouts: Some(&layout_refs),
            bindGroupLayoutCount: 1,
            colorCount: 1,
            depthStencil: DepthStencilState::default(),
            topology: PrimitiveTopology::triangleList,
            cullMode: CullMode::none,
            winding: FaceWinding::counterClockwise,
            sampleCount: 1,
            label: Some(label),
            ..PipelineDesc::default()
        };
        desc.colorTargets[0] = ColorTargetState {
            format,
            blendEnabled: false,
            blend: BlendState::default(),
            writeMask: ColorWriteMask::all,
        };
        let mut error = String::new();
        let pipeline = ctx
            .makePipeline(&desc, Some(&mut error))
            .ok_or_else(|| format!("css_filter pipeline {label} failed: {error}"))?;
        Ok(CompiledPassPipeline { layout, pipeline })
    };

    let downsample = build_pass(
        &mut *ctx,
        &fs_down_mod,
        &fs_down_entry,
        "nux.css_filter.down",
    )?;
    let gaussian = build_pass(
        &mut *ctx,
        &fs_gauss_mod,
        &fs_gauss_entry,
        "nux.css_filter.gauss",
    )?;
    let color_matrix = build_pass(&mut *ctx, &fs_cm_mod, &fs_cm_entry, "nux.css_filter.cm")?;
    let drop_shadow = build_pass(&mut *ctx, &fs_ds_mod, &fs_ds_entry, "nux.css_filter.shadow")?;

    ctx.clearLastError();
    let linear_clamp_sampler = ctx
        .makeSampler(&SamplerDesc {
            minFilter: Filter::linear,
            magFilter: Filter::linear,
            mipmapFilter: Filter::nearest,
            wrapU: WrapMode::clampToEdge,
            wrapV: WrapMode::clampToEdge,
            maxLod: 0.0,
            ..SamplerDesc::default()
        })
        .ok_or_else(|| format!("css_filter sampler failed: {}", ctx.lastError()))?;

    Ok(CompiledFilterPipelines {
        ore_key,
        _shader: shader,
        downsample,
        gaussian,
        color_matrix,
        drop_shadow,
        linear_clamp_sampler,
    })
}

#[inline]
fn unpack_argb_straight(color: ColorInt) -> (f32, f32, f32, f32) {
    let a = ((color >> 24) & 0xFF) as f32 / 255.0;
    let r = ((color >> 16) & 0xFF) as f32 / 255.0;
    let g = ((color >> 8) & 0xFF) as f32 / 255.0;
    let b = (color & 0xFF) as f32 / 255.0;
    (a, r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    const RAW_CSS_FILTER_RSTB: &[u8] = include_bytes!("../shaders/css_filter.rstb");

    fn make_enveloped_slice(
        full: &[u8],
        target: crate::shader_asset::RstbTargetProfile,
    ) -> Vec<u8> {
        let mut out = vec![0u8];
        out.extend_from_slice(&crate::shader_asset::slice_rstb(&full[1..], target).unwrap());
        out
    }

    fn expected_embedded_slice_and_profiles() -> (Vec<u8>, &'static [GpuCanvasShaderProfile]) {
        #[cfg(any(
            feature = "builtin-shaders-all",
            all(
                not(target_arch = "wasm32"),
                any(
                    feature = "builtin-shaders-wgsl",
                    all(target_os = "ios", feature = "builtin-shaders-spirv"),
                    all(not(target_os = "ios"), not(target_os = "android"))
                )
            )
        ))]
        {
            (
                RAW_CSS_FILTER_RSTB.to_vec(),
                &[
                    GpuCanvasShaderProfile::WebGpu,
                    GpuCanvasShaderProfile::WebGl2,
                    GpuCanvasShaderProfile::TrustedAppleMetal,
                    GpuCanvasShaderProfile::TrustedVulkanSpirV,
                ],
            )
        }
        #[cfg(all(
            not(feature = "builtin-shaders-all"),
            target_arch = "wasm32",
            feature = "builtin-shaders-wgsl",
            not(feature = "builtin-shaders-glsl")
        ))]
        {
            (
                crate::rstb_slice::slice_enveloped_rstb(
                    RAW_CSS_FILTER_RSTB,
                    crate::rstb_slice::TargetProfile::WebWgsl,
                    "css_filter.rstb",
                ),
                &[GpuCanvasShaderProfile::WebGpu],
            )
        }
        #[cfg(all(
            not(feature = "builtin-shaders-all"),
            target_arch = "wasm32",
            feature = "builtin-shaders-glsl",
            not(feature = "builtin-shaders-wgsl")
        ))]
        {
            (
                crate::rstb_slice::slice_enveloped_rstb(
                    RAW_CSS_FILTER_RSTB,
                    crate::rstb_slice::TargetProfile::WebGlsl,
                    "css_filter.rstb",
                ),
                &[GpuCanvasShaderProfile::WebGl2],
            )
        }
        #[cfg(all(
            not(feature = "builtin-shaders-all"),
            target_arch = "wasm32",
            any(
                all(feature = "builtin-shaders-wgsl", feature = "builtin-shaders-glsl"),
                all(
                    not(feature = "builtin-shaders-wgsl"),
                    not(feature = "builtin-shaders-glsl")
                )
            )
        ))]
        {
            (
                make_enveloped_slice(
                    RAW_CSS_FILTER_RSTB,
                    crate::shader_asset::RstbTargetProfile::Web,
                ),
                &[
                    GpuCanvasShaderProfile::WebGpu,
                    GpuCanvasShaderProfile::WebGl2,
                ],
            )
        }
        #[cfg(all(
            not(feature = "builtin-shaders-all"),
            not(feature = "builtin-shaders-wgsl"),
            not(feature = "builtin-shaders-spirv"),
            not(target_arch = "wasm32"),
            target_os = "ios"
        ))]
        {
            (
                make_enveloped_slice(
                    RAW_CSS_FILTER_RSTB,
                    crate::shader_asset::RstbTargetProfile::AppleMetal,
                ),
                &[GpuCanvasShaderProfile::TrustedAppleMetal],
            )
        }
        #[cfg(all(
            not(feature = "builtin-shaders-all"),
            not(feature = "builtin-shaders-wgsl"),
            not(target_arch = "wasm32"),
            target_os = "android"
        ))]
        {
            (
                make_enveloped_slice(
                    RAW_CSS_FILTER_RSTB,
                    crate::shader_asset::RstbTargetProfile::AndroidVulkan,
                ),
                &[GpuCanvasShaderProfile::TrustedVulkanSpirV],
            )
        }
    }

    #[test]
    fn builtin_css_filter_rstb_inflates_losslessly() {
        let (expected_bytes, expected_profiles) = expected_embedded_slice_and_profiles();
        let embedded = builtin_css_filter_rstb();
        assert_eq!(embedded, expected_bytes.as_slice());
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(embedded)),
            BUILTIN_CSS_FILTER_SHA256
        );
        for &profile in expected_profiles {
            let artifact = decode_builtin_filter_artifact(embedded, profile)
                .unwrap_or_else(|e| panic!("embedded profile {profile:?} decode failed: {e}"));
            let entries: Vec<&str> = artifact
                .entries()
                .iter()
                .map(|e| e.logical_entry_point.as_str())
                .collect();
            for expected in [
                "vs_main",
                "fs_downsample",
                "fs_gaussian",
                "fs_color_matrix",
                "fs_drop_shadow",
            ] {
                assert!(
                    entries.contains(&expected),
                    "embedded profile {profile:?} missing entry {expected}; got {entries:?}"
                );
            }
        }
    }

    #[test]
    fn target_sliced_css_filter_rstb_preserves_provenance_and_decodes() {
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(RAW_CSS_FILTER_RSTB)),
            BUILTIN_CSS_FILTER_FULL_SHA256
        );
        let web = make_enveloped_slice(
            RAW_CSS_FILTER_RSTB,
            crate::shader_asset::RstbTargetProfile::Web,
        );
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&web)),
            BUILTIN_CSS_FILTER_WEB_SHA256
        );
        assert!(decode_builtin_filter_artifact(&web, GpuCanvasShaderProfile::WebGpu).is_ok());
        assert!(decode_builtin_filter_artifact(&web, GpuCanvasShaderProfile::WebGl2).is_ok());
        assert!(
            decode_builtin_filter_artifact(&web, GpuCanvasShaderProfile::TrustedAppleMetal)
                .is_err()
        );
        assert!(
            decode_builtin_filter_artifact(&web, GpuCanvasShaderProfile::TrustedVulkanSpirV)
                .is_err()
        );
        let web_wgsl = crate::rstb_slice::slice_enveloped_rstb(
            RAW_CSS_FILTER_RSTB,
            crate::rstb_slice::TargetProfile::WebWgsl,
            "css_filter.rstb",
        );
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&web_wgsl)),
            BUILTIN_CSS_FILTER_WEB_WGSL_SHA256
        );
        assert!(decode_builtin_filter_artifact(&web_wgsl, GpuCanvasShaderProfile::WebGpu).is_ok());
        assert!(decode_builtin_filter_artifact(&web_wgsl, GpuCanvasShaderProfile::WebGl2).is_err());
        assert!(
            decode_builtin_filter_artifact(&web_wgsl, GpuCanvasShaderProfile::TrustedAppleMetal)
                .is_err()
        );
        assert!(
            decode_builtin_filter_artifact(&web_wgsl, GpuCanvasShaderProfile::TrustedVulkanSpirV)
                .is_err()
        );
        let web_glsl = crate::rstb_slice::slice_enveloped_rstb(
            RAW_CSS_FILTER_RSTB,
            crate::rstb_slice::TargetProfile::WebGlsl,
            "css_filter.rstb",
        );
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&web_glsl)),
            BUILTIN_CSS_FILTER_WEB_GLSL_SHA256
        );
        assert!(decode_builtin_filter_artifact(&web_glsl, GpuCanvasShaderProfile::WebGl2).is_ok());
        assert!(decode_builtin_filter_artifact(&web_glsl, GpuCanvasShaderProfile::WebGpu).is_err());
        assert!(
            decode_builtin_filter_artifact(&web_glsl, GpuCanvasShaderProfile::TrustedAppleMetal)
                .is_err()
        );
        assert!(
            decode_builtin_filter_artifact(&web_glsl, GpuCanvasShaderProfile::TrustedVulkanSpirV)
                .is_err()
        );
        let apple = make_enveloped_slice(
            RAW_CSS_FILTER_RSTB,
            crate::shader_asset::RstbTargetProfile::AppleMetal,
        );
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&apple)),
            BUILTIN_CSS_FILTER_APPLE_METAL_SHA256
        );
        assert!(
            decode_builtin_filter_artifact(&apple, GpuCanvasShaderProfile::TrustedAppleMetal)
                .is_ok()
        );
        let android = make_enveloped_slice(
            RAW_CSS_FILTER_RSTB,
            crate::shader_asset::RstbTargetProfile::AndroidVulkan,
        );
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&android)),
            BUILTIN_CSS_FILTER_ANDROID_VULKAN_SHA256
        );
        assert!(
            decode_builtin_filter_artifact(&android, GpuCanvasShaderProfile::TrustedVulkanSpirV)
                .is_ok()
        );

        // Verify the build-time slicer produces byte-identical output to canonical
        // `shader_asset::slice_rstb` across all 4 built-in shaders and all profiles.
        for (name, raw) in [
            ("css_filter.rstb", RAW_CSS_FILTER_RSTB),
            ("model3d_pbr.rstb", nux_model3d::RAW_MODEL3D_PBR_RSTB),
            ("scene3d_pbr.rstb", nux_model3d::RAW_SCENE3D_PBR_RSTB),
            ("scene3d_shadow.rstb", nux_model3d::RAW_SCENE3D_SHADOW_RSTB),
        ] {
            assert_eq!(
                crate::rstb_slice::slice_enveloped_rstb(
                    raw,
                    crate::rstb_slice::TargetProfile::All,
                    name
                ),
                raw
            );
            for (build_profile, canonical_profile) in [
                (
                    crate::rstb_slice::TargetProfile::Web,
                    crate::shader_asset::RstbTargetProfile::Web,
                ),
                (
                    crate::rstb_slice::TargetProfile::AppleMetal,
                    crate::shader_asset::RstbTargetProfile::AppleMetal,
                ),
                (
                    crate::rstb_slice::TargetProfile::AndroidVulkan,
                    crate::shader_asset::RstbTargetProfile::AndroidVulkan,
                ),
            ] {
                assert_eq!(
                    crate::rstb_slice::slice_enveloped_rstb(raw, build_profile, name),
                    make_enveloped_slice(raw, canonical_profile),
                    "{name}: build-time slicer diverged from canonical slice_rstb on {build_profile:?}"
                );
            }
        }
    }

    #[test]
    fn builtin_css_filter_rstb_decodes_for_all_four_backends() {
        for profile in [
            GpuCanvasShaderProfile::WebGpu,
            GpuCanvasShaderProfile::WebGl2,
            GpuCanvasShaderProfile::TrustedAppleMetal,
            GpuCanvasShaderProfile::TrustedVulkanSpirV,
        ] {
            let artifact = decode_builtin_filter_artifact(RAW_CSS_FILTER_RSTB, profile)
                .unwrap_or_else(|e| panic!("profile {profile:?} decode failed: {e}"));
            let entries: Vec<&str> = artifact
                .entries()
                .iter()
                .map(|e| e.logical_entry_point.as_str())
                .collect();
            for expected in [
                "vs_main",
                "fs_downsample",
                "fs_gaussian",
                "fs_color_matrix",
                "fs_drop_shadow",
            ] {
                assert!(
                    entries.contains(&expected),
                    "profile {profile:?} missing entry {expected}; got {entries:?}"
                );
            }
        }
    }

    #[test]
    fn gaussian_schedule_normalizes_to_unity_and_caps_working_sigma() {
        for r_px in [
            0.5, 2.0, 4.2, 6.0, 12.0, 24.0, 48.0, 96.0, 192.0, 256.0, 512.0,
        ] {
            let s = plan_gaussian_schedule(r_px, 0);
            let sum =
                s.center_weight + 2.0 * s.pair_weights[..s.pair_count].iter().copied().sum::<f32>();
            assert!(
                (sum - 1.0).abs() < 1e-4,
                "r_px={r_px}: Gaussian weight sum {sum} must equal 1.0"
            );
            assert!(
                s.sigma_eff <= MAX_WORKING_SIGMA_PX + 1e-3,
                "r_px={r_px}: sigma_eff={} exceeded cap (k={})",
                s.sigma_eff,
                s.decimation_k
            );
            // Effective discrete variance in full-res device pixels should match r_px^2 closely
            // once r_px >= 2px (when tail truncation at 10 texels is negligible).
            if r_px >= 2.0 {
                let scale = (1u32 << s.decimation_k) as f32;
                let mut var_working = 0.0f32;
                for j in 0..s.pair_count {
                    var_working += 2.0 * s.pair_weights[j] * s.pair_offsets[j] * s.pair_offsets[j];
                }
                let eff_sigma = var_working.sqrt() * scale;
                assert!(
                    (eff_sigma - r_px).abs() / r_px < 0.08,
                    "r_px={r_px}: effective sigma {eff_sigma} drifted too far from target"
                );
            }
        }
        let android_min = plan_gaussian_schedule(3.0, 2);
        assert_eq!(android_min.decimation_k, 2);
    }

    #[test]
    fn color_matrix_identities_and_composition() {
        assert!(ColorMatrix5x4::IDENTITY.is_identity());
        assert!(ColorMatrix5x4::brightness(1.0).is_identity());
        assert!(ColorMatrix5x4::contrast(1.0).is_identity());
        assert!(ColorMatrix5x4::saturate(1.0).is_identity());
        assert!(ColorMatrix5x4::grayscale(0.0).is_identity());
        assert!(ColorMatrix5x4::hue_rotate(0.0).is_identity());
        assert!(ColorMatrix5x4::hue_rotate(360.0).is_identity());
        assert!(ColorMatrix5x4::sepia(0.0).is_identity());
        assert!(ColorMatrix5x4::invert(0.0).is_identity());

        // Brightness(0.5) followed by Invert(1.0) on white (1,1,1,1) -> (0.5,0.5,0.5,1).
        let m = ColorMatrix5x4::then(ColorMatrix5x4::brightness(0.5), ColorMatrix5x4::invert(1.0));
        let r = m.r[0] + m.r[1] + m.r[2] + m.r[3] + m.offset[0];
        assert!((r - 0.5).abs() < 1e-4);
    }

    #[test]
    fn bucketed_filter_policy_subrect_uv_and_shrink_bounds() {
        use crate::shader_hook_runner::{
            BucketedTargetDecision, CapacityReusePolicy, MAX_SHADER_AGGREGATE_TARGET_BYTES,
            plan_bucketed_target,
        };

        // 1. Sub-rect UV bounds strictly clamp inside `[0.5 / backing, (active - 0.5) / backing]`.
        let (rect, bounds) = subrect_uv_and_bounds(1231, 855, 1344, 896);
        assert!((rect[2] - 1231.0 / 1344.0).abs() < 1e-6);
        assert!((rect[3] - 855.0 / 896.0).abs() < 1e-6);
        assert!((bounds[0] - 0.5 / 1344.0).abs() < 1e-6);
        assert!((bounds[1] - 0.5 / 896.0).abs() < 1e-6);
        assert!((bounds[2] - 1230.5 / 1344.0).abs() < 1e-6);
        assert!((bounds[3] - 854.5 / 896.0).abs() < 1e-6);
        // 1x1 active region inside larger backing still produces valid degenerate clamp at texel 0.
        let (r1, b1) = subrect_uv_and_bounds(1, 1, 16, 16);
        assert!((r1[2] - 1.0 / 16.0).abs() < 1e-6);
        assert_eq!(b1[0], b1[2]);
        assert_eq!(b1[1], b1[3]);

        // 2. Small mip target (< 64px, e.g. 23x15 backdrop blur mip) starts exact, buckets
        //    on upward growth to 16px multiples, and reuses across +/- oscillations.
        let p = Some(CapacityReusePolicy::FILTER_TARGET);
        let d0 = plan_bucketed_target(None, 23, 15, 4096, MAX_SHADER_AGGREGATE_TARGET_BYTES, p);
        assert_eq!(
            d0,
            BucketedTargetDecision::Allocate {
                backing_w: 23,
                backing_h: 15,
            }
        );
        let d1 = plan_bucketed_target(
            Some((23, 15, 23, 15, 0)),
            25,
            16,
            4096,
            MAX_SHADER_AGGREGATE_TARGET_BYTES,
            p,
        );
        assert_eq!(
            d1,
            BucketedTargetDecision::Allocate {
                backing_w: 48,
                backing_h: 32,
            }
        );
        // Tiny mip (< 256 KiB excess) waits `settle_shrink_frames` (30) before shrinking,
        // avoiding thrash on small scale oscillations.
        let mut streak = 0u16;
        for _ in 0..29 {
            match plan_bucketed_target(
                Some((48, 32, 21, 12, streak)),
                21,
                12,
                4096,
                MAX_SHADER_AGGREGATE_TARGET_BYTES,
                p,
            ) {
                BucketedTargetDecision::Reuse { new_shrink_streak } => {
                    streak = new_shrink_streak;
                }
                other => panic!("unexpected early shrink at streak={streak}: {other:?}"),
            }
        }
        assert_eq!(
            plan_bucketed_target(
                Some((48, 32, 21, 12, streak)),
                21,
                12,
                4096,
                MAX_SHADER_AGGREGATE_TARGET_BYTES,
                p,
            ),
            BucketedTargetDecision::Allocate {
                backing_w: 21,
                backing_h: 12,
            }
        );

        // 3. Large target dramatically oversized (> 2x bytes and >= 256 KiB excess)
        //    reclaims promptly after 4 steady frames.
        let mut fast_streak = 0u16;
        for _ in 0..3 {
            match plan_bucketed_target(
                Some((1280, 960, 200, 200, fast_streak)),
                200,
                200,
                4096,
                MAX_SHADER_AGGREGATE_TARGET_BYTES,
                p,
            ) {
                BucketedTargetDecision::Reuse { new_shrink_streak } => {
                    fast_streak = new_shrink_streak;
                }
                other => panic!("unexpected shrink before 4th steady frame: {other:?}"),
            }
        }
        assert_eq!(
            plan_bucketed_target(
                Some((1280, 960, 200, 200, fast_streak)),
                200,
                200,
                4096,
                MAX_SHADER_AGGREGATE_TARGET_BYTES,
                p,
            ),
            BucketedTargetDecision::Allocate {
                backing_w: 200,
                backing_h: 200,
            }
        );
    }

    #[test]
    fn filter_surface_state_scratch_and_settle_shrink_helpers_behave_accurately() {
        let mut state = FilterSurfaceState::default();
        assert!(state.output_canvas().is_none());
        assert!(!state.has_scratch());
        assert!(!state.should_shrink_settled_output(100));
        state.release_scratch();
        assert!(!state.has_scratch());
    }

    #[test]
    fn filter_gpu_cache_prewarms_all_four_passes_once_and_shares_pipelines_across_routes() {
        use nux_ore_metal::context::{
            Context, ContextApi, FrameDescriptor, ShaderPrewarmPipelineHint, ShaderTarget,
        };
        use nux_ore_metal::gpu_resource::{AnyResourceHandle, ResourceHandle};
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroupLayout, DeferredPipeline, DeferredSampler, DeferredShaderModule,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc,
            RenderPassDesc, SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
        };
        use std::cell::{Cell, RefCell};
        use std::ffi::c_void;

        struct FilterSpyOre {
            base: Context,
            supports_prewarm: bool,
            has_capacity: Rc<Cell<bool>>,
            eviction_gen: Rc<Cell<u64>>,
            prewarm_hints: Rc<RefCell<Vec<(String, Option<String>, bool, bool)>>>,
            module_compiles: Rc<Cell<usize>>,
            pipeline_compiles: Rc<Cell<usize>>,
            next_id: u32,
        }
        impl FilterSpyOre {
            fn alloc(&mut self) -> u32 {
                let id = self.next_id;
                self.next_id += 1;
                id
            }
        }
        #[allow(non_snake_case)]
        impl ContextApi for FilterSpyOre {
            fn contextBase(&self) -> &Context {
                &self.base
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
            fn setLastError(&self, msg: &str) {
                self.base.setLastError(msg);
            }
            fn makeBuffer(&mut self, _: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeTexture(&mut self, _: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeTextureViewImpl(&mut self, _: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                Some(ResourceHandle::new(None, DeferredSampler::new(id, 1, None, None)).erase())
            }
            fn makeShaderModule(&mut self, desc: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
                self.module_compiles.set(self.module_compiles.get() + 1);
                let id = self.alloc();
                let mut m = DeferredShaderModule::new(id, 1, None, None);
                if desc.bindingMapBytes.is_some() && desc.bindingMapSize > 0 {
                    m.base.applyBindingMapFromDesc(desc);
                }
                Some(ResourceHandle::new(None, m).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroupLayout::new(id, 1, None, None, desc))
                        .erase(),
                )
            }
            fn makePipeline(
                &mut self,
                desc: &PipelineDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<AnyResourceHandle> {
                self.pipeline_compiles.set(self.pipeline_compiles.get() + 1);
                let id = self.alloc();
                DeferredPipeline::new(id, 1, None, None, desc)
                    .map(|p| ResourceHandle::new(None, p).erase())
            }
            fn makeBindGroup(&mut self, _: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                None
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                None
            }
            #[allow(unsafe_code)]
            unsafe fn wrapRiveTexture(
                &mut self,
                _: *mut c_void,
                _: u32,
                _: u32,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn shaderTarget(&self) -> ShaderTarget {
                if cfg!(target_os = "ios")
                    && !cfg!(any(
                        feature = "builtin-shaders-all",
                        feature = "builtin-shaders-wgsl"
                    ))
                {
                    ShaderTarget::msl
                } else if cfg!(target_os = "android")
                    && !cfg!(any(
                        feature = "builtin-shaders-all",
                        feature = "builtin-shaders-wgsl"
                    ))
                {
                    ShaderTarget::spirv
                } else {
                    ShaderTarget::wgsl
                }
            }
            fn supportsShaderPrewarm(&self) -> bool {
                self.supports_prewarm
            }
            fn hasShaderPrewarmCapacity(&self) -> bool {
                self.supports_prewarm && self.has_capacity.get()
            }
            fn shaderPrewarmEvictionGeneration(&self) -> u64 {
                self.eviction_gen.get()
            }
            fn prewarmShaderSource(
                &mut self,
                code: &[u8],
                hint: Option<&ShaderPrewarmPipelineHint>,
            ) -> bool {
                if !self.supports_prewarm || !self.has_capacity.get() || code.is_empty() {
                    return false;
                }
                if let Some(h) = hint {
                    self.prewarm_hints.borrow_mut().push((
                        h.vertex_entry.clone(),
                        h.fragment_entry.clone(),
                        h.color_targets.first().is_some_and(|c| c.blendEnabled),
                        h.speculative,
                    ));
                }
                true
            }
        }

        struct StubFactory {
            inner: crate::NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for StubFactory {
            fn make_render_buffer(
                &mut self,
                t: crate::RenderBufferType,
                f: crate::RenderBufferFlags,
                sz: usize,
            ) -> Box<dyn crate::RenderBuffer> {
                self.inner.make_render_buffer(t, f, sz)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn crate::RenderShader> {
                self.inner
                    .make_linear_gradient(sx, sy, ex, ey, colors, stops)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn crate::RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, colors, stops)
            }
            fn make_render_path(
                &mut self,
                raw: crate::RawPath,
                rule: crate::FillRule,
            ) -> Box<dyn crate::RenderPath> {
                self.inner.make_render_path(raw, rule)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn crate::RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn crate::RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn crate::RenderImage>, crate::ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
        }

        let has_cap = Rc::new(Cell::new(false));
        let eviction_gen = Rc::new(Cell::new(0u64));
        let hints = Rc::new(RefCell::new(Vec::new()));
        let mods = Rc::new(Cell::new(0));
        let pipes = Rc::new(Cell::new(0));
        let ore: OreContextHandle = Rc::new(RefCell::new(FilterSpyOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            supports_prewarm: true,
            has_capacity: Rc::clone(&has_cap),
            eviction_gen: Rc::clone(&eviction_gen),
            prewarm_hints: Rc::clone(&hints),
            module_compiles: Rc::clone(&mods),
            pipeline_compiles: Rc::clone(&pipes),
            next_id: 1,
        }));
        let mut fac = StubFactory {
            inner: crate::NullFactory,
            ore: Rc::clone(&ore),
        };

        // 1. Declined when bounded prewarm capacity is temporarily full -> retries cleanly.
        let mut route1_cache = FilterGpuCache::new();
        assert!(!route1_cache.prewarm_pipelines(&mut fac));
        assert!(hints.borrow().is_empty());

        // 2. Once capacity is available, enqueues all 4 css_filter.rstb pass PSOs
        //    with `blendEnabled = false`, `speculative = false`, and 0 sync compiles.
        has_cap.set(true);
        assert!(route1_cache.prewarm_pipelines(&mut fac));
        assert_eq!(hints.borrow().len(), 4, "must prewarm all 4 css_filter passes");
        assert!(hints.borrow().iter().all(|(_, fs, blend, spec)| {
            fs.is_some() && !*blend && !*spec
        }));
        assert_eq!(mods.get(), 0);
        assert_eq!(pipes.get(), 0);

        // 3. Repeated prewarm on Route 2 (fresh FilterGpuCache on same OreContext) is O(1) no-op.
        let mut route2_cache = FilterGpuCache::new();
        assert!(route2_cache.prewarm_pipelines(&mut fac));
        assert_eq!(hints.borrow().len(), 4);

        // 3b. Advancing backend eviction generation invalidates SharedFilterPrewarmState so
        //     evicted css_filter.rstb PSOs re-admit cleanly, then settle back to O(1) no-op.
        eviction_gen.set(1);
        assert!(route2_cache.prewarm_pipelines(&mut fac));
        assert_eq!(
            hints.borrow().len(),
            8,
            "eviction generation advance must re-admit all 4 css_filter passes"
        );
        assert!(route2_cache.prewarm_pipelines(&mut fac));
        assert_eq!(hints.borrow().len(), 8);

        // 4. First `ensure_pipelines` compiles once (1 module + 4 pipelines), and Route 2's
        //    fresh `FilterGpuCache` reuses the shared `OreContext` cache with 0 compiles!
        let _ = route1_cache.ensure_pipelines(&ore, None).expect("route1");
        assert_eq!(mods.get(), 1);
        assert_eq!(pipes.get(), 4);
        assert_eq!(route1_cache.pipeline_generation(), 1);

        let _ = route2_cache.ensure_pipelines(&ore, None).expect("route2");
        assert_eq!(
            mods.get(),
            1,
            "Route 2 FilterGpuCache must reuse shared OreContext shader module"
        );
        assert_eq!(
            pipes.get(),
            4,
            "Route 2 FilterGpuCache must reuse shared OreContext filter pipelines"
        );
        assert_eq!(route2_cache.pipeline_generation(), 0);

        // 5. Deferred commit-token abandonment safety: abandoned cold frame recreates on retry,
        //    while committed frame is shared across routes with 0 compiles!
        let tok0 = Arc::new(DeferredFrameCommitToken::new_pending());
        let _ = route1_cache.ensure_pipelines(&ore, Some(&tok0)).expect("tok0");
        let pipes_after_tok0 = pipes.get();
        assert_eq!(pipes_after_tok0, 8, "switching to deferred token compiles deferred handles");

        // Abandon tok0 (stays false); retry with tok1 MUST recompile!
        let tok1 = Arc::new(DeferredFrameCommitToken::new_pending());
        let _ = route1_cache.ensure_pipelines(&ore, Some(&tok1)).expect("tok1");
        assert_eq!(pipes.get(), 12, "abandoned deferred frame must recompile filter pipelines");

        // Commit tok1 -> Route 2 on Frame 2 (tok2) hits shared cache with 0 compiles!
        tok1.mark_committed();
        let tok2 = Arc::new(DeferredFrameCommitToken::new_pending());
        let mut route3_cache = FilterGpuCache::new();
        let _ = route3_cache.ensure_pipelines(&ore, Some(&tok2)).expect("tok2");
        assert_eq!(
            pipes.get(),
            12,
            "committed deferred filter pipelines must share across routes with 0 compiles"
        );
    }

    #[test]
    fn filter_bind_group_cache_hits_steady_state_invalidates_cleanly_and_stays_bounded() {
        use nux_ore_metal::context::{
            ActiveRenderPass, CanvasTextureInfo, Context, ContextApi, FrameDescriptor, ShaderTarget,
        };
        use nux_ore_metal::gpu_resource::{AnyResourceHandle, ResourceHandle};
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroup, DeferredBindGroupLayout, DeferredBuffer, DeferredPipeline,
            DeferredSampler, DeferredShaderModule, DeferredTexture, DeferredTextureView,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc,
            RenderPassDesc, SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
            TextureViewDimension,
        };
        use std::cell::{Cell, RefCell};
        use std::ffi::c_void;

        struct NoopActivePass;
        #[allow(non_snake_case)]
        impl ActiveRenderPass for NoopActivePass {
            fn isFinished(&self) -> bool {
                false
            }
            fn finish(&self) {}
        }

        struct CountingPass {
            draws: Rc<Cell<usize>>,
        }
        #[allow(non_snake_case)]
        impl RenderPassApi for CountingPass {
            fn asAny(&self) -> &dyn std::any::Any {
                self
            }
            fn asAnyMut(&mut self) -> &mut dyn std::any::Any {
                self
            }
            fn intoAny(self: Box<Self>) -> Box<dyn std::any::Any> {
                self
            }
            fn activeToken(&self) -> std::rc::Weak<dyn ActiveRenderPass> {
                std::rc::Weak::<NoopActivePass>::new()
            }
            fn setPipeline(&mut self, _: Option<&AnyResourceHandle>) {}
            fn setBindGroup(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: Option<&[u32]>, _: u32) {}
            fn setVertexBuffer(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: u32) {}
            fn setIndexBuffer(
                &mut self,
                _: Option<&AnyResourceHandle>,
                _: nux_ore_metal::types::IndexFormat,
                _: u32,
            ) {
            }
            fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
            fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn setStencilReference(&mut self, _: u32) {}
            fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
            fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {
                self.draws.set(self.draws.get() + 1);
            }
            fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {
                self.draws.set(self.draws.get() + 1);
            }
            fn finish(&mut self) {}
            fn validate(&self) {}
        }

        #[derive(Default)]
        struct SpyStats {
            bind_groups: usize,
            wrap_canvas_sample: usize,
            wrap_canvas_color: usize,
            textures: usize,
            draws: Rc<Cell<usize>>,
            next_id: u32,
            last_canvas_tex_id: u32,
            last_canvas_view_id: u32,
            last_bg_id: u32,
            fail_textures_from: Option<usize>,
        }

        struct RegisteredStream {
            stream: nux_ore_metal::ore_cmd::ore_command_buffer::SharedOreCommandBuffer,
            identity: usize,
        }
        impl RegisteredStream {
            fn new() -> Self {
                let stream = Rc::new(RefCell::new(
                    nux_ore_metal::ore_cmd::ore_command_buffer::OreCommandBuffer::default(),
                ));
                let identity = stream.borrow().recorderIdentity();
                nux_ore_metal::cmd::live_recorder_registry::register_recorder(identity);
                Self { stream, identity }
            }
            fn take_destroyed_handles(&self) -> Vec<u32> {
                let q = self.stream.borrow().destroyQueue().upgrade().unwrap();
                let mut guard = q.lock().unwrap();
                guard.drain(..).map(|d| d.handle).collect()
            }
        }
        impl Drop for RegisteredStream {
            fn drop(&mut self) {
                nux_ore_metal::cmd::live_recorder_registry::unregister_recorder(self.identity);
            }
        }

        struct BgSpyOre {
            base: Context,
            target: ShaderTarget,
            recording: bool,
            stats: Rc<RefCell<SpyStats>>,
            stream: nux_ore_metal::ore_cmd::ore_command_buffer::SharedOreCommandBuffer,
        }
        impl BgSpyOre {
            fn alloc(&self) -> u32 {
                let mut s = self.stats.borrow_mut();
                s.next_id += 1;
                s.next_id
            }
        }
        #[allow(non_snake_case)]
        impl ContextApi for BgSpyOre {
            fn contextBase(&self) -> &Context {
                &self.base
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
            fn setLastError(&self, msg: &str) {
                self.base.setLastError(msg);
            }
            fn isRecording(&self) -> bool {
                self.recording
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredBuffer::new(id, 1, None, None, desc.size, desc.usage),
                    )
                    .erase(),
                )
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                {
                    let mut st = self.stats.borrow_mut();
                    let next_idx = st.textures + 1;
                    if st.fail_textures_from.is_some_and(|from| next_idx >= from) {
                        return None;
                    }
                    st.textures = next_idx;
                }
                let id = self.alloc();
                Some(
                    ResourceHandle::new_texture(
                        None,
                        DeferredTexture::new(id, 1, Some(&self.stream), None, desc),
                    )
                    .erase(),
                )
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            id,
                            1,
                            Some(&self.stream),
                            None,
                            desc.texture.cloned(),
                            desc,
                        ),
                    )
                    .erase(),
                )
            }
            fn makeSampler(&mut self, _: &SamplerDesc) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                Some(ResourceHandle::new(None, DeferredSampler::new(id, 1, None, None)).erase())
            }
            fn makeShaderModule(&mut self, desc: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                let mut m = DeferredShaderModule::new(id, 1, None, None);
                if desc.bindingMapBytes.is_some() && desc.bindingMapSize > 0 {
                    m.base.applyBindingMapFromDesc(desc);
                }
                Some(ResourceHandle::new(None, m).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroupLayout::new(id, 1, None, None, desc))
                        .erase(),
                )
            }
            fn makePipeline(
                &mut self,
                desc: &PipelineDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                DeferredPipeline::new(id, 1, None, None, desc)
                    .map(|p| ResourceHandle::new(None, p).erase())
            }
            fn makeBindGroup(&mut self, desc: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                {
                    let mut s = self.stats.borrow_mut();
                    s.bind_groups += 1;
                    s.last_bg_id = id;
                }
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredBindGroup::new(id, 1, Some(&self.stream), None, desc),
                    )
                    .erase(),
                )
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                Some(Box::new(CountingPass {
                    draws: Rc::clone(&self.stats.borrow().draws),
                }))
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            fn recordWrapCanvasImage(&mut self, info: CanvasTextureInfo) -> Option<AnyResourceHandle> {
                self.stats.borrow_mut().wrap_canvas_sample += 1;
                let tex = self.makeTexture(&TextureDesc {
                    width: info.width.max(1),
                    height: info.height.max(1),
                    depthOrArrayLayers: 1,
                    format: TextureFormat::rgba8unorm,
                    renderTarget: true,
                    numMipmaps: 1,
                    sampleCount: 1,
                    ..TextureDesc::default()
                })?;
                self.stats.borrow_mut().last_canvas_tex_id = ore_resource_key(&tex).deferred_handle;
                let view = self.makeTextureViewImpl(&TextureViewDesc {
                    texture: Some(&tex),
                    dimension: TextureViewDimension::texture2D,
                    aspect: TextureAspect::all,
                    baseMipLevel: 0,
                    mipCount: 1,
                    baseLayer: 0,
                    layerCount: 1,
                })?;
                self.stats.borrow_mut().last_canvas_view_id = ore_resource_key(&view).deferred_handle;
                Some(view)
            }
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasSampleView(
                &mut self,
                info: CanvasTextureInfo,
            ) -> Option<AnyResourceHandle> {
                self.recordWrapCanvasImage(info)
            }
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTextureInfo(
                &mut self,
                info: CanvasTextureInfo,
            ) -> Option<AnyResourceHandle> {
                self.stats.borrow_mut().wrap_canvas_color += 1;
                let tex = self.makeTexture(&TextureDesc {
                    width: info.width.max(1),
                    height: info.height.max(1),
                    depthOrArrayLayers: 1,
                    format: TextureFormat::rgba8unorm,
                    renderTarget: true,
                    numMipmaps: 1,
                    sampleCount: 1,
                    ..TextureDesc::default()
                })?;
                self.makeTextureViewImpl(&TextureViewDesc {
                    texture: Some(&tex),
                    dimension: TextureViewDimension::texture2D,
                    aspect: TextureAspect::all,
                    baseMipLevel: 0,
                    mipCount: 1,
                    baseLayer: 0,
                    layerCount: 1,
                })
            }
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                None
            }
            #[allow(unsafe_code)]
            unsafe fn wrapRiveTexture(
                &mut self,
                _: *mut c_void,
                _: u32,
                _: u32,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn shaderTarget(&self) -> ShaderTarget {
                self.target
            }
        }

        struct StubImg {
            id: usize,
            w: u32,
            h: u32,
            size_state: crate::RenderImageSizeState,
        }
        impl crate::RenderImage for StubImg {
            fn image_size_state(&self) -> &crate::RenderImageSizeState {
                &self.size_state
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn retain_image(&self) -> Rc<dyn crate::RenderImage> {
                Rc::new(StubImg {
                    id: self.id,
                    w: self.w,
                    h: self.h,
                    size_state: crate::RenderImageSizeState::default(),
                })
            }
            fn image_identity(&self) -> usize {
                self.id
            }
            fn width(&self) -> u32 {
                self.w
            }
            fn height(&self) -> u32 {
                self.h
            }
        }

        struct StubCanvas {
            w: u32,
            h: u32,
            img: Rc<dyn crate::RenderImage>,
        }
        impl crate::RenderCanvas for StubCanvas {
            fn width(&self) -> u32 {
                self.w
            }
            fn height(&self) -> u32 {
                self.h
            }
            fn is_backed(&self) -> bool {
                true
            }
            fn render_image(&self) -> Rc<dyn crate::RenderImage> {
                Rc::clone(&self.img)
            }
            fn begin_frame_with_mode(
                &mut self,
                _: ColorInt,
                _: crate::RenderCanvasFrameMode,
            ) -> Result<Box<dyn crate::RenderCanvasFrame>, crate::RenderCanvasError> {
                Err(crate::RenderCanvasError::unsupported())
            }
        }

        fn make_canvas(w: u32, h: u32, id: usize) -> RenderCanvasHandle {
            let img: Rc<dyn crate::RenderImage> = Rc::new(StubImg {
                id,
                w,
                h,
                size_state: crate::RenderImageSizeState::default(),
            });
            Rc::new(RefCell::new(Box::new(StubCanvas { w, h, img })))
        }

        struct TokenHost {
            token: Rc<RefCell<Option<Arc<DeferredFrameCommitToken>>>>,
        }
        impl crate::DeferredCanvasHost for TokenHost {
            fn make_content_canvas(&mut self, w: u32, h: u32) -> Option<RenderCanvasHandle> {
                Some(make_canvas(w, h, 0x1000))
            }
            fn content_canvas_image(
                &mut self,
                canvas: &RenderCanvasHandle,
            ) -> Option<Rc<dyn crate::RenderImage>> {
                Some(canvas.borrow().render_image())
            }
            fn begin_canvas_content(
                &mut self,
                _: RenderCanvasHandle,
                _: ColorInt,
            ) -> Option<Box<dyn crate::Renderer>> {
                None
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
            fn deferred_frame_commit_token(&self) -> Option<Arc<DeferredFrameCommitToken>> {
                self.token.borrow().clone()
            }
        }

        struct EphemeralFilterOreWrapper {
            base: Context,
            inner: OreContextHandle,
        }
        #[allow(non_snake_case)]
        impl ContextApi for EphemeralFilterOreWrapper {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn inlineReplayContext(&self) -> Option<WeakOreContextHandle> {
                Some(Rc::downgrade(&self.inner))
            }
            fn features(&self) -> Features {
                self.inner.borrow().features()
            }
            fn lastError(&self) -> String {
                self.inner.borrow().lastError()
            }
            fn clearLastError(&self) {
                self.inner.borrow().clearLastError();
            }
            fn setLastError(&self, msg: &str) {
                self.inner.borrow().setLastError(msg);
            }
            fn isRecording(&self) -> bool {
                self.inner.borrow().isRecording()
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makeBuffer(desc)
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makeTexture(desc)
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makeTextureViewImpl(desc)
            }
            fn makeSampler(&mut self, desc: &SamplerDesc) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makeSampler(desc)
            }
            fn makeShaderModule(&mut self, desc: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makeShaderModule(desc)
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makeBindGroupLayout(desc)
            }
            fn makePipeline(
                &mut self,
                desc: &PipelineDesc<'_>,
                err: Option<&mut String>,
            ) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makePipeline(desc, err)
            }
            fn makeBindGroup(&mut self, desc: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makeBindGroup(desc)
            }
            fn beginRenderPass(
                &mut self,
                desc: &RenderPassDesc<'_>,
                err: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                self.inner.borrow_mut().beginRenderPass(desc, err)
            }
            fn beginFrame(&mut self, desc: &FrameDescriptor) {
                self.inner.borrow_mut().beginFrame(desc);
            }
            fn endFrame(&mut self) {
                self.inner.borrow_mut().endFrame();
            }
            fn waitForGPU(&mut self) {
                self.inner.borrow_mut().waitForGPU();
            }
            fn recordWrapCanvasImage(&mut self, info: CanvasTextureInfo) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().recordWrapCanvasImage(info)
            }
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasSampleView(
                &mut self,
                info: CanvasTextureInfo,
            ) -> Option<AnyResourceHandle> {
                unsafe { self.inner.borrow_mut().wrapCanvasSampleView(info) }
            }
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTextureInfo(
                &mut self,
                info: CanvasTextureInfo,
            ) -> Option<AnyResourceHandle> {
                unsafe { self.inner.borrow_mut().wrapCanvasTextureInfo(info) }
            }
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTexture(&mut self, ptr: *mut c_void) -> Option<AnyResourceHandle> {
                unsafe { self.inner.borrow_mut().wrapCanvasTexture(ptr) }
            }
            #[allow(unsafe_code)]
            unsafe fn wrapRiveTexture(
                &mut self,
                ptr: *mut c_void,
                w: u32,
                h: u32,
            ) -> Option<AnyResourceHandle> {
                unsafe { self.inner.borrow_mut().wrapRiveTexture(ptr, w, h) }
            }
            fn shaderTarget(&self) -> ShaderTarget {
                self.inner.borrow().shaderTarget()
            }
        }

        struct TestFactory {
            inner: crate::NullFactory,
            ore: OreContextHandle,
            host: crate::DeferredCanvasHostHandle,
            next_canvas_id: usize,
            ephemeral_ore: bool,
            frame_id: Option<u64>,
        }
        impl Factory for TestFactory {
            fn render_frame_id(&self) -> Option<u64> {
                self.frame_id
            }
            fn make_render_buffer(
                &mut self,
                t: crate::RenderBufferType,
                f: crate::RenderBufferFlags,
                sz: usize,
            ) -> Box<dyn crate::RenderBuffer> {
                self.inner.make_render_buffer(t, f, sz)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn crate::RenderShader> {
                self.inner
                    .make_linear_gradient(sx, sy, ex, ey, colors, stops)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn crate::RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, colors, stops)
            }
            fn make_render_path(
                &mut self,
                raw: crate::RawPath,
                rule: crate::FillRule,
            ) -> Box<dyn crate::RenderPath> {
                self.inner.make_render_path(raw, rule)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn crate::RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn crate::RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn crate::RenderImage>, crate::ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
            fn make_deferred_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn crate::RenderCanvas>, crate::RenderCanvasError> {
                self.next_canvas_id += 1;
                let id = self.next_canvas_id;
                let img: Rc<dyn crate::RenderImage> = Rc::new(StubImg {
                    id,
                    w: width,
                    h: height,
                    size_state: crate::RenderImageSizeState::default(),
                });
                Ok(Box::new(StubCanvas {
                    w: width,
                    h: height,
                    img,
                }))
            }
            fn ore(&mut self) -> Option<OreContextHandle> {
                if self.ephemeral_ore {
                    let base = nux_ore_metal::share_context_backend_base(
                        self.ore.borrow().contextBase(),
                    );
                    Some(Rc::new(RefCell::new(EphemeralFilterOreWrapper {
                        base,
                        inner: Rc::clone(&self.ore),
                    })))
                } else {
                    Some(Rc::clone(&self.ore))
                }
            }
            fn canvas_content_host(&mut self) -> Option<crate::DeferredCanvasHostHandle> {
                Some(Rc::clone(&self.host))
            }
            fn deferred_canvas_host(&mut self) -> Option<crate::DeferredCanvasHostHandle> {
                Some(Rc::clone(&self.host))
            }
        }

        let (_, embedded_profiles) = expected_embedded_slice_and_profiles();
        let non_vulkan_target = embedded_profiles.iter().find_map(|p| match p {
            GpuCanvasShaderProfile::WebGpu => Some(ShaderTarget::wgsl),
            GpuCanvasShaderProfile::TrustedAppleMetal => Some(ShaderTarget::msl),
            GpuCanvasShaderProfile::WebGl2 => Some(ShaderTarget::glsl),
            GpuCanvasShaderProfile::TrustedVulkanSpirV => None,
        });
        let token_slot: Rc<RefCell<Option<Arc<DeferredFrameCommitToken>>>> =
            Rc::new(RefCell::new(None));
        let host: crate::DeferredCanvasHostHandle = Rc::new(RefCell::new(TokenHost {
            token: Rc::clone(&token_slot),
        }));

        if let Some(target) = non_vulkan_target {
            let drop_stream = RegisteredStream::new();
            let stats = Rc::new(RefCell::new(SpyStats::default()));
            let ore: OreContextHandle = Rc::new(RefCell::new(BgSpyOre {
                base: nux_ore_metal::new_context_backend_base(Features::default(), None),
                target,
                recording: true,
                stats: Rc::clone(&stats),
                stream: Rc::clone(&drop_stream.stream),
            }));
            let mut factory = TestFactory {
                inner: crate::NullFactory,
                ore: Rc::clone(&ore),
                host: Rc::clone(&host),
                next_canvas_id: 10,
                ephemeral_ore: false,
                frame_id: None,
            };
            let mut cache = FilterGpuCache::new();
            let mut state = FilterSurfaceState::default();
            let blur_shadow_spec = CssFilterSpec {
                blur_px: 12.0,
                color_matrix: ColorMatrix5x4::saturate(1.2),
                drop_shadow: Some(DropShadowSpec {
                    offset_x_px: 2.0,
                    offset_y_px: 4.0,
                    blur_px: 6.0,
                    color: 0x8000_0000,
                }),
                min_decimation_k: 0,
            };
            let src_a = make_canvas(128, 128, 1001);

            // 1. Sessionless deferred (recording=true, token=None) MUST NOT cache BGs or canvas views.
            let _ = cache
                .execute_element_filter(&mut factory, &mut state, &src_a, None, &blur_shadow_spec)
                .expect("sessionless f0");
            assert!(state.bg_cache.borrow().cached_bind_groups.is_empty());
            assert!(cache.view_cache.borrow().sample_views.is_empty());

            // 2. Cold Frame 0 with commit token: wraps src_a once and creates pass BGs.
            let tok0 = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok0));
            let _ = cache
                .execute_element_filter(&mut factory, &mut state, &src_a, None, &blur_shadow_spec)
                .expect("cold f0");
            assert_eq!(
                Rc::strong_count(&src_a),
                1,
                "FilterSurfaceState must only hold Weak ref to pooled source canvas"
            );
            let bgs_after_f0 = stats.borrow().bind_groups;
            let wraps_after_f0 = stats.borrow().wrap_canvas_sample;
            let draws_after_f0 = stats.borrow().draws.get();
            assert!(bgs_after_f0 > 0);
            assert!(draws_after_f0 > 0);

            // 3. Abandon Frame 0 (tok0 stays false) -> Frame 1 MUST evict & rebuild all BGs and views!
            let tok1 = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok1));
            let _ = cache
                .execute_element_filter(&mut factory, &mut state, &src_a, None, &blur_shadow_spec)
                .expect("retry f1");
            assert!(
                stats.borrow().bind_groups > bgs_after_f0,
                "abandoned deferred frame must rebuild filter bind groups"
            );
            assert!(
                stats.borrow().wrap_canvas_sample > wraps_after_f0,
                "abandoned deferred frame must re-wrap source canvas"
            );

            // 4. Commit Frame 1 (`tok1 = true`) -> warm Frames 2..5 hit cache with ZERO BGs and ZERO wraps!
            tok1.mark_committed();
            let bgs_warm_base = stats.borrow().bind_groups;
            let wraps_warm_base = stats.borrow().wrap_canvas_sample;
            let draws_warm_base = stats.borrow().draws.get();
            for _ in 0..4 {
                let tok_w = Arc::new(DeferredFrameCommitToken::new_pending());
                *token_slot.borrow_mut() = Some(Arc::clone(&tok_w));
                let _ = cache
                    .execute_element_filter(&mut factory, &mut state, &src_a, None, &blur_shadow_spec)
                    .expect("warm frame");
                tok_w.mark_committed();
                assert_eq!(
                    Rc::strong_count(&src_a),
                    1,
                    "warm cache hits must never pin pooled source canvas"
                );
            }
            assert_eq!(
                stats.borrow().bind_groups,
                bgs_warm_base,
                "steady-state warm FilterRunner frames must allocate 0 new BindGroups"
            );
            assert_eq!(
                stats.borrow().wrap_canvas_sample,
                wraps_warm_base,
                "steady-state warm FilterRunner frames must do 0 source canvas wraps"
            );
            assert!(
                stats.borrow().draws.get() > draws_warm_base,
                "warm FilterRunner frames must still execute draws"
            );

            // 5. Replacing/dropping source canvas and resizing scratch targets invalidates cleanly!
            let src_b = make_canvas(256, 256, 1002);
            let tok_resize = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_resize));
            let _ = cache
                .execute_element_filter(&mut factory, &mut state, &src_b, None, &blur_shadow_spec)
                .expect("resized f");
            tok_resize.mark_committed();
            assert!(
                stats.borrow().bind_groups > bgs_warm_base,
                "resized/replaced source canvas must rebuild BindGroups cleanly"
            );
            drop(src_a);
            let tok_after_drop = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_after_drop));
            let bgs_before_b_warm = stats.borrow().bind_groups;
            let _ = cache
                .execute_element_filter(&mut factory, &mut state, &src_b, None, &blur_shadow_spec)
                .expect("warm src_b");
            tok_after_drop.mark_committed();
            assert_eq!(
                stats.borrow().bind_groups,
                bgs_before_b_warm,
                "warm frame after pruning dropped canvas must hit src_b cache with 0 BGs"
            );
            assert_eq!(
                cache.view_cache.borrow().sample_views.len(),
                1,
                "dropped canvas weak view must be pruned immediately"
            );

            // 6. Culled/idle FilterSurfaceState eviction safety: dropping a pooled source canvas
            //    while the caching surface never executes again MUST release BindGroup ->
            //    TextureView -> native Texture immediately on sweep AND on sibling execution!
            let cm_only = CssFilterSpec {
                blur_px: 0.0,
                color_matrix: ColorMatrix5x4::brightness(1.1),
                drop_shadow: None,
                min_decimation_k: 0,
            };
            let mut culled_state = FilterSurfaceState::default();
            let culled_src = make_canvas(96, 96, 1501);
            let tok_c0 = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_c0));
            let _ = cache
                .execute_element_filter(&mut factory, &mut culled_state, &culled_src, None, &cm_only)
                .expect("culled filter f0");
            tok_c0.mark_committed();
            let (culled_bg_id, culled_view_id, culled_tex_id) = {
                let s = stats.borrow();
                (s.last_bg_id, s.last_canvas_view_id, s.last_canvas_tex_id)
            };
            let _ = drop_stream.take_destroyed_handles();
            drop(culled_src);
            sweep_dead_canvas_bind_groups(&ore);
            let destroyed = drop_stream.take_destroyed_handles();
            let bg_pos = destroyed.iter().position(|&h| h == culled_bg_id);
            let view_pos = destroyed.iter().position(|&h| h == culled_view_id);
            let tex_pos = destroyed.iter().position(|&h| h == culled_tex_id);
            assert!(
                bg_pos.is_some() && view_pos.is_some() && tex_pos.is_some(),
                "sweep must immediately release culled filter surface bg/view/tex; destroyed={destroyed:?}"
            );
            assert!(
                bg_pos.unwrap() < view_pos.unwrap() && view_pos.unwrap() < tex_pos.unwrap(),
                "dead-canvas sweep must drop BindGroup -> TextureView -> Texture in order; destroyed={destroyed:?}"
            );
            assert!(culled_state.bg_cache.borrow().cached_bind_groups.is_empty());
            assert!(
                !cache
                    .view_cache
                    .borrow()
                    .sample_views
                    .iter()
                    .any(|e| e.canvas.strong_count() == 0)
            );

            // Also verify auto-sweep when a sibling filter executes on the next frame!
            let culled_src2 = make_canvas(96, 96, 1502);
            let tok_c1 = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_c1));
            let _ = cache
                .execute_element_filter(&mut factory, &mut culled_state, &culled_src2, None, &cm_only)
                .expect("culled filter f1");
            tok_c1.mark_committed();
            let (culled_bg_id2, culled_view_id2, culled_tex_id2) = {
                let s = stats.borrow();
                (s.last_bg_id, s.last_canvas_view_id, s.last_canvas_tex_id)
            };
            let _ = drop_stream.take_destroyed_handles();
            drop(culled_src2);
            let tok_sib = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_sib));
            let _ = cache
                .execute_element_filter(&mut factory, &mut state, &src_b, None, &blur_shadow_spec)
                .expect("sibling filter");
            tok_sib.mark_committed();
            let destroyed2 = drop_stream.take_destroyed_handles();
            assert!(
                destroyed2.contains(&culled_bg_id2)
                    && destroyed2.contains(&culled_view_id2)
                    && destroyed2.contains(&culled_tex_id2),
                "sibling filter on next frame must auto-sweep culled filter surface's dead canvas backing"
            );

            // 7. Strict LRU bounds under churn (40 distinct canvases) + clean scratch/teardown drop!
            let mut live_canvases = Vec::new();
            for i in 0..40usize {
                let c = make_canvas(64, 64, 2000 + i);
                let tok = Arc::new(DeferredFrameCommitToken::new_pending());
                *token_slot.borrow_mut() = Some(Arc::clone(&tok));
                let _ = cache
                    .execute_element_filter(&mut factory, &mut state, &c, None, &cm_only)
                    .expect("churn");
                tok.mark_committed();
                live_canvases.push(c);
                assert!(
                    cache.view_cache.borrow().sample_views.len() <= MAX_CACHED_SHARED_CANVAS_VIEWS
                );
                assert!(state.bg_cache.borrow().cached_bind_groups.len() <= MAX_CACHED_FILTER_BGS);
            }
            state.release_scratch();
            assert!(state.bg_cache.borrow().cached_bind_groups.is_empty());
            state.clear();
            assert!(state.output_canvas().is_none());

            // 7b. Ephemeral ORE wrapper (`OwnedContext` pattern on immediate WebGPU/WebGL2):
            //     `FilterSurfaceState::ensure_ore` and `FilterGpuCache::ensure_pipelines` MUST
            //     preserve targets, pipelines, and BindGroups across fresh per-draw wrappers,
            //     and `FilterGpuCache::sweep_dead_canvas_caches` must work after wrappers drop!
            let eph_stream = RegisteredStream::new();
            let eph_stats = Rc::new(RefCell::new(SpyStats::default()));
            let eph_ore: OreContextHandle = Rc::new(RefCell::new(BgSpyOre {
                base: nux_ore_metal::new_context_backend_base(Features::default(), None),
                target,
                recording: false,
                stats: Rc::clone(&eph_stats),
                stream: Rc::clone(&eph_stream.stream),
            }));
            let mut eph_factory = TestFactory {
                inner: crate::NullFactory,
                ore: Rc::clone(&eph_ore),
                host: Rc::clone(&host),
                next_canvas_id: 400,
                ephemeral_ore: true,
                frame_id: Some(1),
            };
            let mut eph_cache = FilterGpuCache::new();
            let mut eph_state = FilterSurfaceState::default();
            let eph_src = make_canvas(128, 128, 4001);
            let _ = eph_cache
                .execute_element_filter(&mut eph_factory, &mut eph_state, &eph_src, None, &cm_only)
                .expect("ephemeral filter f0");
            let eph_bgs_f0 = eph_stats.borrow().bind_groups;
            let eph_wraps_f0 = eph_stats.borrow().wrap_canvas_sample;
            let eph_pipe_gen = eph_cache.pipeline_generation();
            let (eph_bg_id, eph_view_id, eph_tex_id) = {
                let s = eph_stats.borrow();
                (s.last_bg_id, s.last_canvas_view_id, s.last_canvas_tex_id)
            };
            for f in 2..=4u64 {
                eph_factory.frame_id = Some(f);
                let fresh_wrapper = eph_factory.ore().expect("fresh wrapper");
                assert!(
                    eph_state.matches_ore_context(&fresh_wrapper),
                    "FilterSurfaceState::matches_ore_context must recognize fresh ephemeral wrapper"
                );
                let _ = eph_cache
                    .execute_element_filter(&mut eph_factory, &mut eph_state, &eph_src, None, &cm_only)
                    .expect("ephemeral filter warm");
            }
            assert_eq!(
                eph_stats.borrow().bind_groups,
                eph_bgs_f0,
                "ephemeral ORE wrappers must hit cached FilterRunner BindGroups with 0 new BGs"
            );
            assert_eq!(
                eph_stats.borrow().wrap_canvas_sample,
                eph_wraps_f0,
                "ephemeral ORE wrappers must hit cached source canvas views with 0 new wraps"
            );
            assert_eq!(eph_cache.pipeline_generation(), eph_pipe_gen);
            let _ = eph_stream.take_destroyed_handles();
            drop(eph_src);
            eph_cache.sweep_dead_canvas_caches();
            let eph_destroyed = eph_stream.take_destroyed_handles();
            assert!(
                eph_destroyed.contains(&eph_bg_id)
                    && eph_destroyed.contains(&eph_view_id)
                    && eph_destroyed.contains(&eph_tex_id),
                "FilterGpuCache::sweep_dead_canvas_caches must upgrade stable OreContext after ephemeral wrappers drop"
            );

            // 7c. Context::clearSharedCaches() re-registration on warm FilterSurfaceState hit:
            let eph_src2 = make_canvas(128, 128, 4002);
            eph_factory.frame_id = Some(5);
            let _ = eph_cache
                .execute_element_filter(&mut eph_factory, &mut eph_state, &eph_src2, None, &cm_only)
                .expect("filter before clearSharedCaches");
            let (eph_bg2, eph_view2, eph_tex2) = {
                let s = eph_stats.borrow();
                (s.last_bg_id, s.last_canvas_view_id, s.last_canvas_tex_id)
            };
            eph_ore.borrow().contextBase().clearSharedCaches();
            eph_factory.frame_id = Some(6);
            let _ = eph_cache
                .execute_element_filter(&mut eph_factory, &mut eph_state, &eph_src2, None, &cm_only)
                .expect("warm filter hit after clearSharedCaches");
            let _ = eph_stream.take_destroyed_handles();
            drop(eph_src2);
            crate::notify_pooled_canvas_evicted();
            eph_cache.sweep_dead_canvas_caches_if_evicted();
            let eph_destroyed2 = eph_stream.take_destroyed_handles();
            assert!(
                eph_destroyed2.contains(&eph_bg2)
                    && eph_destroyed2.contains(&eph_view2)
                    && eph_destroyed2.contains(&eph_tex2),
                "FilterSurfaceState must re-register sweeper after Context::clearSharedCaches()"
            );
        }

        // 8. Vulkan (`ShaderTarget::spirv`): never caches canvas sample views (preserving
        //    `prepareForFragmentShaderRead`), while still caching internal scratch BGs!
        if embedded_profiles.contains(&GpuCanvasShaderProfile::TrustedVulkanSpirV) {
            let vk_stream = RegisteredStream::new();
            let vk_stats = Rc::new(RefCell::new(SpyStats::default()));
            let vk_ore: OreContextHandle = Rc::new(RefCell::new(BgSpyOre {
                base: nux_ore_metal::new_context_backend_base(Features::default(), None),
                target: ShaderTarget::spirv,
                recording: true,
                stats: Rc::clone(&vk_stats),
                stream: Rc::clone(&vk_stream.stream),
            }));
            let mut factory = TestFactory {
                inner: crate::NullFactory,
                ore: Rc::clone(&vk_ore),
                host: Rc::clone(&host),
                next_canvas_id: 100,
                ephemeral_ore: false,
                frame_id: None,
            };
            let mut vk_cache = FilterGpuCache::new();
            let mut vk_state = FilterSurfaceState::default();
            let blur_only = CssFilterSpec {
                blur_px: 12.0,
                color_matrix: ColorMatrix5x4::IDENTITY,
                drop_shadow: None,
                min_decimation_k: 0,
            };
            let vk_src = make_canvas(128, 128, 3001);
            let tok_vk0 = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_vk0));
            let _ = vk_cache
                .execute_element_filter(&mut factory, &mut vk_state, &vk_src, None, &blur_only)
                .expect("vk f0");
            tok_vk0.mark_committed();
            let vk_bgs_f0 = vk_stats.borrow().bind_groups;
            let vk_wraps_f0 = vk_stats.borrow().wrap_canvas_sample;
            assert!(vk_bgs_f0 >= 3, "blur k>=1 uses >=3 passes");
            assert!(vk_cache.view_cache.borrow().sample_views.is_empty());

            let tok_vk1 = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_vk1));
            let _ = vk_cache
                .execute_element_filter(&mut factory, &mut vk_state, &vk_src, None, &blur_only)
                .expect("vk f1");
            tok_vk1.mark_committed();
            assert_eq!(
                vk_stats.borrow().wrap_canvas_sample,
                vk_wraps_f0 + 1,
                "Vulkan must re-wrap source canvas every frame for layout sync"
            );
            assert_eq!(
                vk_stats.borrow().bind_groups,
                vk_bgs_f0 + 1,
                "Vulkan must still hit cached BindGroups for all internal scratch passes (only pass 0 rebuilds)"
            );
        }

        // 9. Pooled transient filter outputs + shared FilterScratchPool across 8 siblings,
        //    mount/unmount churn, culled-sibling scratch sweep, and idle TTL eviction!
        if let Some(target) = non_vulkan_target {
            struct SimpleTestPool {
                available: Vec<RenderCanvasHandle>,
                in_use: Vec<RenderCanvasHandle>,
                allocs: usize,
                next_id: usize,
            }
            impl SimpleTestPool {
                fn new() -> Self {
                    Self {
                        available: Vec::new(),
                        in_use: Vec::new(),
                        allocs: 0,
                        next_id: 90_000,
                    }
                }
                fn begin_frame(&mut self) {
                    let mut still = Vec::new();
                    for c in self.in_use.drain(..) {
                        if Rc::strong_count(&c) == 1 {
                            self.available.push(c);
                        } else {
                            still.push(c);
                        }
                    }
                    self.in_use = still;
                }
            }
            impl crate::RenderCanvasPool for SimpleTestPool {
                fn acquire_bucketed_canvas(
                    &mut self,
                    _host: &mut dyn crate::DeferredCanvasHost,
                    width: u32,
                    height: u32,
                    _max_dim: u32,
                    _max_bucket_bytes: u64,
                ) -> Option<(RenderCanvasHandle, u32, u32)> {
                    if let Some(pos) = self.available.iter().position(|c| {
                        let b = c.borrow();
                        b.width() >= width && b.height() >= height && Rc::strong_count(c) == 1
                    }) {
                        let c = self.available.remove(pos);
                        let (w, h) = {
                            let b = c.borrow();
                            (b.width(), b.height())
                        };
                        let h_out = Rc::clone(&c);
                        self.in_use.push(c);
                        return Some((h_out, w, h));
                    }
                    self.allocs += 1;
                    self.next_id += 1;
                    let c = make_canvas(width, height, self.next_id);
                    let h_out = Rc::clone(&c);
                    self.in_use.push(c);
                    Some((h_out, width, height))
                }
                fn acquire_exact_canvas(
                    &mut self,
                    host: &mut dyn crate::DeferredCanvasHost,
                    width: u32,
                    height: u32,
                ) -> Option<RenderCanvasHandle> {
                    self.acquire_bucketed_canvas(host, width, height, 4096, u64::MAX)
                        .map(|(c, _, _)| c)
                }
                fn release_unused_canvas(&mut self, canvas: &RenderCanvasHandle) {
                    if let Some(pos) = self.in_use.iter().position(|c| Rc::ptr_eq(c, canvas)) {
                        let c = self.in_use.remove(pos);
                        self.available.push(c);
                    }
                }
                fn take_retained_canvas(
                    &mut self,
                    width: u32,
                    height: u32,
                    _allow_oversized: bool,
                    _max_bucket_bytes: u64,
                ) -> Option<(RenderCanvasHandle, u32, u32)> {
                    let pos = self.available.iter().position(|c| {
                        let b = c.borrow();
                        b.width() == width && b.height() == height && Rc::strong_count(c) == 1
                    })?;
                    let c = self.available.remove(pos);
                    Some((c, width, height))
                }
                fn recycle_retained_canvas(
                    &mut self,
                    canvas: RenderCanvasHandle,
                    _domain: Option<&crate::CanvasDomainTag>,
                    commit_token: Option<std::sync::Weak<DeferredFrameCommitToken>>,
                ) {
                    let in_flight = commit_token
                        .as_ref()
                        .and_then(std::sync::Weak::upgrade)
                        .is_some_and(|t| t.is_in_flight());
                    if Rc::strong_count(&canvas) == 1 && !in_flight {
                        self.available.push(canvas);
                    } else {
                        self.in_use.push(canvas);
                    }
                }
            }

            let pool_stream = RegisteredStream::new();
            let pool_stats = Rc::new(RefCell::new(SpyStats::default()));
            let pool_ore: OreContextHandle = Rc::new(RefCell::new(BgSpyOre {
                base: nux_ore_metal::new_context_backend_base(Features::default(), None),
                target,
                recording: true,
                stats: Rc::clone(&pool_stats),
                stream: Rc::clone(&pool_stream.stream),
            }));
            let mut factory = TestFactory {
                inner: crate::NullFactory,
                ore: Rc::clone(&pool_ore),
                host: Rc::clone(&host),
                next_canvas_id: 200,
                ephemeral_ore: false,
                frame_id: None,
            };
            let mut cache = FilterGpuCache::new();
            let mut pool = SimpleTestPool::new();
            let spec = CssFilterSpec {
                blur_px: 12.0,
                color_matrix: ColorMatrix5x4::saturate(1.2),
                drop_shadow: Some(DropShadowSpec {
                    offset_x_px: 0.0,
                    offset_y_px: 4.0,
                    blur_px: 6.0,
                    color: 0x8000_0000,
                }),
                min_decimation_k: 0,
            };
            let sources: Vec<RenderCanvasHandle> = (0..8)
                .map(|i| make_canvas(128, 128, 7000 + i))
                .collect();
            let mut states: Vec<FilterSurfaceState> =
                (0..8).map(|_| FilterSurfaceState::default()).collect();

            // Frame 0: warm 8 sibling blurred+shadowed filters sharing ONE scratch pyramid!
            pool.begin_frame();
            cache.begin_frame();
            let tok0 = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok0));
            let mut f0_outputs = Vec::new();
            for (st, src) in states.iter_mut().zip(sources.iter()) {
                let out = cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        st,
                        src,
                        None,
                        &spec,
                        Some(&mut pool),
                        false,
                    )
                    .expect("pooled f0")
                    .expect("pooled f0 output");
                assert_eq!(st.retained_bytes(), 0, "transient pooled filter retains 0 private output bytes");
                f0_outputs.push(out.canvas);
            }
            tok0.mark_committed();
            drop(f0_outputs);
            assert_eq!(pool.allocs, 8, "8 simultaneous sibling outputs leased on Frame 0");
            assert!(cache.has_scratch() && cache.scratch_retained_bytes() > 0);
            let warm_tex_base = pool_stats.borrow().textures;
            let warm_bgs_base = pool_stats.borrow().bind_groups;
            let warm_sample_wraps_base = pool_stats.borrow().wrap_canvas_sample;
            let warm_color_wraps_base = pool_stats.borrow().wrap_canvas_color;

            // Frames 1..=3 (steady 8 siblings): 0 warm canvas allocs, 0 warm scratch textures,
            // 0 warm BindGroups, 0 warm sample/color wraps!
            for _ in 1..=3 {
                pool.begin_frame();
                cache.begin_frame();
                let tok = Arc::new(DeferredFrameCommitToken::new_pending());
                *token_slot.borrow_mut() = Some(Arc::clone(&tok));
                let mut outs = Vec::new();
                for (st, src) in states.iter_mut().zip(sources.iter()) {
                    let out = cache
                        .execute_element_filter_with_pool(
                            &mut factory,
                            st,
                            src,
                            None,
                            &spec,
                            Some(&mut pool),
                            false,
                        )
                        .expect("pooled warm")
                        .expect("pooled warm output");
                    outs.push(out.canvas);
                }
                tok.mark_committed();
                drop(outs);
            }
            assert_eq!(pool.allocs, 8, "0 warm output canvas allocs across steady 8-sibling frames");
            assert_eq!(
                pool_stats.borrow().textures,
                warm_tex_base,
                "0 warm ORE scratch/wrap texture allocs across steady 8-sibling frames"
            );
            assert_eq!(
                pool_stats.borrow().bind_groups,
                warm_bgs_base,
                "0 warm BindGroup allocs across steady 8-sibling frames"
            );
            assert_eq!(pool_stats.borrow().wrap_canvas_sample, warm_sample_wraps_base);
            assert_eq!(pool_stats.borrow().wrap_canvas_color, warm_color_wraps_base);

            // Frame 4 (mount/unmount churn): replace 4 sibling states with fresh defaults ->
            // 0 warm canvas allocs, 0 warm ORE scratch textures, 0 warm view wraps!
            for slot in &mut states[4..] {
                *slot = FilterSurfaceState::default();
            }
            pool.begin_frame();
            cache.begin_frame();
            let tok4 = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok4));
            let mut f4_outs = Vec::new();
            for (st, src) in states.iter_mut().zip(sources.iter()) {
                let out = cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        st,
                        src,
                        None,
                        &spec,
                        Some(&mut pool),
                        false,
                    )
                    .expect("pooled mount/unmount")
                    .expect("pooled mount/unmount output");
                f4_outs.push(out.canvas);
            }
            tok4.mark_committed();
            drop(f4_outs);
            assert_eq!(pool.allocs, 8, "mount/unmount must reuse pooled output canvases (0 allocs)");
            assert_eq!(
                pool_stats.borrow().textures,
                warm_tex_base,
                "mount/unmount must reuse shared FilterScratchPool (0 scratch makeTexture allocs)"
            );
            assert_eq!(pool_stats.borrow().wrap_canvas_sample, warm_sample_wraps_base);
            assert_eq!(pool_stats.borrow().wrap_canvas_color, warm_color_wraps_base);

            // Growing shared scratch on sibling 0 sweeps dead scratch-referencing BGs on culled sibling 1!
            assert!(!states[1].bg_cache.borrow().cached_bind_groups.is_empty());
            let big_src = make_canvas(256, 256, 7999);
            pool.begin_frame();
            cache.begin_frame();
            let tok5 = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok5));
            let _ = cache
                .execute_element_filter_with_pool(
                    &mut factory,
                    &mut states[0],
                    &big_src,
                    None,
                    &spec,
                    Some(&mut pool),
                    false,
                )
                .expect("grow scratch");
            tok5.mark_committed();
            assert!(
                states[1]
                    .bg_cache
                    .borrow()
                    .cached_bind_groups
                    .iter()
                    .all(|e| e.scratch_weaks.iter().all(Option::is_none)),
                "growing shared scratch must immediately sweep dead scratch BGs on culled siblings"
            );

            // Idle TTL eviction reclaims 100% of shared scratch after FILTER_SCRATCH_IDLE_EVICT_FRAMES.
            for _ in 0..FILTER_SCRATCH_IDLE_EVICT_FRAMES {
                cache.begin_frame();
            }
            assert!(!cache.has_scratch());
            assert_eq!(cache.scratch_retained_bytes(), 0);
            cache.clear();
            assert!(cache.view_cache.borrow().is_empty());

            // -----------------------------------------------------------------
            // 10. Regression (P1 #2): scratch budget trimming must ONLY evict
            //     slots not needed by the current invocation (never dropping
            //     `ping_a` that `plan_set` just planned as `Reuse`!).
            //     Scenario: 2300x2300 full-res blur (k=0, ping_a ~21.16 MB) +
            //     2048x2048 half-res blur (k=1, downsample[0] 1024x1024 = 4 MB).
            //     Next frame runs 2300x2300 first -> trims downsample[0] cleanly
            //     and reuses ping_a with 0 errors and 0 ping_a reallocations.
            // -----------------------------------------------------------------
            let mut trim_cache = FilterGpuCache::new();
            let mut trim_pool = SimpleTestPool::new();
            let mut st_full = FilterSurfaceState::default();
            let mut st_half = FilterSurfaceState::default();
            let src_2300 = make_canvas(2300, 2300, 8100);
            let src_2048 = make_canvas(2048, 2048, 8101);
            let spec_k0 = CssFilterSpec {
                blur_px: 4.0,
                color_matrix: ColorMatrix5x4::IDENTITY,
                drop_shadow: None,
                min_decimation_k: 0,
            };
            let spec_k1 = CssFilterSpec {
                blur_px: 16.0,
                color_matrix: ColorMatrix5x4::IDENTITY,
                drop_shadow: None,
                min_decimation_k: 0,
            };
            // Frame 0: 2300x2300 (k=0) allocates ping_a, then 2048x2048 (k=1) adds downsample[0].
            trim_pool.begin_frame();
            trim_cache.begin_frame();
            let tok_t0 = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_t0));
            let o_full_0 = trim_cache
                .execute_element_filter_with_pool(
                    &mut factory,
                    &mut st_full,
                    &src_2300,
                    None,
                    &spec_k0,
                    Some(&mut trim_pool),
                    false,
                )
                .expect("frame 0 2300x2300 k=0 must succeed")
                .expect("output");
            let o_half_0 = trim_cache
                .execute_element_filter_with_pool(
                    &mut factory,
                    &mut st_half,
                    &src_2048,
                    None,
                    &spec_k1,
                    Some(&mut trim_pool),
                    false,
                )
                .expect("frame 0 2048x2048 k=1 must succeed")
                .expect("output");
            tok_t0.mark_committed();
            drop((o_full_0, o_half_0));
            assert!(trim_cache.scratch_pool.ping_a.primary.is_some());
            assert!(
                trim_cache
                    .scratch_pool
                    .downsample_chain
                    .first()
                    .is_some_and(ScratchSlot::has_any),
                "frame 0 k=1 filter must allocate downsample_chain[0]"
            );
            let ping_a_key_before = ore_resource_key(
                &trim_cache
                    .scratch_pool
                    .ping_a
                    .primary
                    .as_ref()
                    .expect("ping_a")
                    .view,
            );

            // Frame 1: 2300x2300 (k=0) runs first while scratch holds ping_a (21.16 MB) +
            // downsample[0] (4 MB) > remaining budget (64 MiB - 2*21.16 MB).
            // Must trim unneeded downsample[0] and REUSE ping_a cleanly!
            trim_pool.begin_frame();
            trim_cache.begin_frame();
            let tok_t1 = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_t1));
            let o_full_1 = trim_cache
                .execute_element_filter_with_pool(
                    &mut factory,
                    &mut st_full,
                    &src_2300,
                    None,
                    &spec_k0,
                    Some(&mut trim_pool),
                    false,
                )
                .expect("frame 1 2300x2300 k=0 must NOT fail by trimming needed ping_a")
                .expect("output");
            tok_t1.mark_committed();
            drop(o_full_1);
            assert!(
                trim_cache.scratch_pool.downsample_chain.is_empty(),
                "unneeded downsample_chain[0] must be trimmed under tight budget"
            );
            assert_eq!(
                ore_resource_key(
                    &trim_cache
                        .scratch_pool
                        .ping_a
                        .primary
                        .as_ref()
                        .expect("ping_a preserved")
                        .view,
                ),
                ping_a_key_before,
                "needed ping_a must be reused intact without reallocation"
            );
            trim_cache.clear();

            // -----------------------------------------------------------------
            // 11. Regression (P2 #4): `prev_frame_max` compares consecutive frame
            //     high-water marks rather than the last sibling pass:
            //     (a) Multi-sibling steady frames (400x400 then 100x100) steadily
            //         advance `shrink_streak` and reclaim oversized 1280x960 scratch.
            //     (b) Single continuously shrinking filter (400 -> 384 -> ... -> 256)
            //         resets `shrink_streak` every frame (0 mid-animation shrinks)
            //         and only reclaims after settling for 4 steady frames.
            // -----------------------------------------------------------------
            // (a) Multi-sibling settle-shrink:
            let mut shrink_cache = FilterGpuCache::new();
            let mut shrink_pool = SimpleTestPool::new();
            let mut st_a = FilterSurfaceState::default();
            let mut st_b = FilterSurfaceState::default();
            let src_big = make_canvas(1280, 960, 8200);
            let src_med = make_canvas(400, 400, 8201);
            let src_sml = make_canvas(100, 100, 8202);
            shrink_pool.begin_frame();
            shrink_cache.begin_frame();
            let tok_s0 = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_s0));
            let o_big = shrink_cache
                .execute_element_filter_with_pool(
                    &mut factory,
                    &mut st_a,
                    &src_big,
                    None,
                    &spec_k0,
                    Some(&mut shrink_pool),
                    false,
                )
                .expect("big f0")
                .expect("big out");
            tok_s0.mark_committed();
            drop(o_big);
            assert_eq!(
                shrink_cache
                    .scratch_pool
                    .ping_a
                    .primary
                    .as_ref()
                    .map(|s| (s.width, s.height)),
                Some((1280, 960))
            );
            // Run 5 frames with BOTH 400x400 (first) AND 100x100 (second):
            // high-water mark is steadily (400, 400), > 2x smaller & >= 256 KiB excess.
            for _ in 0..5 {
                shrink_pool.begin_frame();
                shrink_cache.begin_frame();
                let tok = Arc::new(DeferredFrameCommitToken::new_pending());
                *token_slot.borrow_mut() = Some(Arc::clone(&tok));
                let om = shrink_cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        &mut st_a,
                        &src_med,
                        None,
                        &spec_k0,
                        Some(&mut shrink_pool),
                        false,
                    )
                    .expect("med")
                    .expect("med out");
                let os = shrink_cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        &mut st_b,
                        &src_sml,
                        None,
                        &spec_k0,
                        Some(&mut shrink_pool),
                        false,
                    )
                    .expect("sml")
                    .expect("sml out");
                tok.mark_committed();
                drop((om, os));
            }
            // One more begin_frame triggers fast_shrink (4 steady frames at 400x400),
            // dropping the oversized 1280x960 ping_a so the next frame allocates 400x400!
            shrink_pool.begin_frame();
            shrink_cache.begin_frame();
            assert!(
                shrink_cache.scratch_pool.ping_a.is_empty(),
                "steady multi-sibling frames must advance shrink_streak and reclaim oversized 1280x960 scratch"
            );
            let tok_s_after = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_s_after));
            let om_after = shrink_cache
                .execute_element_filter_with_pool(
                    &mut factory,
                    &mut st_a,
                    &src_med,
                    None,
                    &spec_k0,
                    Some(&mut shrink_pool),
                    false,
                )
                .expect("med after shrink")
                .expect("out");
            tok_s_after.mark_committed();
            drop(om_after);
            assert_eq!(
                shrink_cache
                    .scratch_pool
                    .ping_a
                    .primary
                    .as_ref()
                    .map(|s| (s.width, s.height)),
                Some((400, 400))
            );
            shrink_cache.clear();

            // (b) Single continuously shrinking filter must NOT shrink mid-animation:
            let mut anim_cache = FilterGpuCache::new();
            let mut anim_pool = SimpleTestPool::new();
            let mut st_anim = FilterSurfaceState::default();
            anim_pool.begin_frame();
            anim_cache.begin_frame();
            let tok_a0 = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_a0));
            let o_a0 = anim_cache
                .execute_element_filter_with_pool(
                    &mut factory,
                    &mut st_anim,
                    &src_big,
                    None,
                    &spec_k0,
                    Some(&mut anim_pool),
                    false,
                )
                .expect("anim f0")
                .expect("out");
            tok_a0.mark_committed();
            drop(o_a0);
            let anim_ping_key = ore_resource_key(
                &anim_cache
                    .scratch_pool
                    .ping_a
                    .primary
                    .as_ref()
                    .expect("ping_a")
                    .view,
            );
            for step in 0..10u32 {
                let dim = 400 - step * 16;
                let src_step = make_canvas(dim, dim, 8300 + step as usize);
                anim_pool.begin_frame();
                anim_cache.begin_frame();
                assert_eq!(
                    anim_cache
                        .scratch_pool
                        .ping_a
                        .primary
                        .as_ref()
                        .map(|s| ore_resource_key(&s.view)),
                    Some(anim_ping_key),
                    "continuously resizing filter at step {step} ({dim}px) must NOT shrink mid-animation"
                );
                let tok = Arc::new(DeferredFrameCommitToken::new_pending());
                *token_slot.borrow_mut() = Some(Arc::clone(&tok));
                let oa = anim_cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        &mut st_anim,
                        &src_step,
                        None,
                        &spec_k0,
                        Some(&mut anim_pool),
                        false,
                    )
                    .expect("anim step")
                    .expect("out");
                tok.mark_committed();
                drop(oa);
            }
            // Once settled at 256x256 for 4 consecutive frames, oversized 1280x960 reclaims cleanly.
            let src_settled = make_canvas(256, 256, 8399);
            for _ in 0..4 {
                anim_pool.begin_frame();
                anim_cache.begin_frame();
                let tok = Arc::new(DeferredFrameCommitToken::new_pending());
                *token_slot.borrow_mut() = Some(Arc::clone(&tok));
                let oa = anim_cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        &mut st_anim,
                        &src_settled,
                        None,
                        &spec_k0,
                        Some(&mut anim_pool),
                        false,
                    )
                    .expect("settled")
                    .expect("out");
                tok.mark_committed();
                drop(oa);
            }
            anim_pool.begin_frame();
            anim_cache.begin_frame();
            assert!(
                anim_cache.scratch_pool.ping_a.is_empty(),
                "settled single filter must reclaim oversized 1280x960 scratch after 4 steady frames"
            );
            anim_cache.clear();

            // -----------------------------------------------------------------
            // 12. Regression (Round 2 P2 #2): Idle scratch remaining after
            //     trimming MUST count against the pooled output budget (so e.g.
            //     a 2800x2800 color-matrix filter with an idle 1024x1024 scratch
            //     does NOT lease an oversized 2816x2816 canvas past 64 MiB).
            // -----------------------------------------------------------------
            {
                struct CapHonoringPool {
                    available: Vec<RenderCanvasHandle>,
                    in_use: Vec<RenderCanvasHandle>,
                }
                impl RenderCanvasPool for CapHonoringPool {
                    fn acquire_bucketed_canvas(
                        &mut self,
                        host: &mut dyn crate::DeferredCanvasHost,
                        width: u32,
                        height: u32,
                        _max_dim: u32,
                        max_bucket_bytes: u64,
                    ) -> Option<(RenderCanvasHandle, u32, u32)> {
                        if let Some(pos) = self.available.iter().position(|c| {
                            let b = c.borrow();
                            let bytes = rgba_bytes(b.width(), b.height());
                            b.width() >= width
                                && b.height() >= height
                                && bytes <= max_bucket_bytes
                                && Rc::strong_count(c) == 1
                        }) {
                            let c = self.available.remove(pos);
                            let (bw, bh) = {
                                let b = c.borrow();
                                (b.width(), b.height())
                            };
                            self.in_use.push(Rc::clone(&c));
                            return Some((c, bw, bh));
                        }
                        if rgba_bytes(width, height) > max_bucket_bytes {
                            return None;
                        }
                        let c = host.make_content_canvas(width, height)?;
                        self.in_use.push(Rc::clone(&c));
                        Some((c, width, height))
                    }
                    fn acquire_exact_canvas(
                        &mut self,
                        host: &mut dyn crate::DeferredCanvasHost,
                        width: u32,
                        height: u32,
                    ) -> Option<RenderCanvasHandle> {
                        let c = host.make_content_canvas(width, height)?;
                        self.in_use.push(Rc::clone(&c));
                        Some(c)
                    }
                    fn release_unused_canvas(&mut self, _: &RenderCanvasHandle) {}
                    fn take_retained_canvas(
                        &mut self,
                        _: u32,
                        _: u32,
                        _: bool,
                        _: u64,
                    ) -> Option<(RenderCanvasHandle, u32, u32)> {
                        None
                    }
                    fn recycle_retained_canvas(
                        &mut self,
                        _: RenderCanvasHandle,
                        _: Option<&crate::CanvasDomainTag>,
                        _: Option<std::sync::Weak<DeferredFrameCommitToken>>,
                    ) {
                    }
                }

                let mut bud_cache = FilterGpuCache::new();
                let mut bud_pool = CapHonoringPool {
                    available: vec![make_canvas(2816, 2816, 8400)],
                    in_use: Vec::new(),
                };
                let mut st_blur = FilterSurfaceState::default();
                let mut st_cm = FilterSurfaceState::default();
                let src_1024 = make_canvas(1024, 1024, 8401);
                let src_2800 = make_canvas(2800, 2800, 8402);
                let spec_cm = CssFilterSpec {
                    blur_px: 0.0,
                    color_matrix: ColorMatrix5x4::saturate(0.8),
                    drop_shadow: None,
                    min_decimation_k: 0,
                };
                // Frame 0: seed a 1024x1024 (4 MiB) ping_a scratch texture.
                bud_cache.begin_frame();
                let tok_b0 = Arc::new(DeferredFrameCommitToken::new_pending());
                *token_slot.borrow_mut() = Some(Arc::clone(&tok_b0));
                let _ = bud_cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        &mut st_blur,
                        &src_1024,
                        None,
                        &spec_k0,
                        Some(&mut bud_pool),
                        false,
                    )
                    .expect("seed 1024 scratch");
                tok_b0.mark_committed();
                // Frame 1: 2800x2800 color-matrix filter (31.36 MB src + 31.36 MB exact out +
                // 4.19 MB idle ping_a <= 64 MiB). Must NOT lease the 2816x2816 canvas (which
                // would push total over 64 MiB)!
                bud_cache.begin_frame();
                let tok_b1 = Arc::new(DeferredFrameCommitToken::new_pending());
                *token_slot.borrow_mut() = Some(Arc::clone(&tok_b1));
                let out_cm = bud_cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        &mut st_cm,
                        &src_2800,
                        None,
                        &spec_cm,
                        Some(&mut bud_pool),
                        false,
                    )
                    .expect("2800x2800 cm")
                    .expect("out");
                tok_b1.mark_committed();
                let (out_bw, out_bh) = {
                    let b = out_cm.canvas.borrow();
                    (b.width(), b.height())
                };
                let total_live = rgba_bytes(2800, 2800)
                    + rgba_bytes(out_bw, out_bh)
                    + bud_cache.scratch_retained_bytes();
                assert!(
                    total_live <= crate::shader_hook_runner::MAX_SHADER_AGGREGATE_TARGET_BYTES,
                    "source + leased output ({out_bw}x{out_bh}) + idle scratch ({}B) = {total_live}B must stay <= 64 MiB",
                    bud_cache.scratch_retained_bytes()
                );
                assert_eq!((out_bw, out_bh), (2800, 2800));
                bud_cache.clear();
            }

            // -----------------------------------------------------------------
            // 13. Regression (Round 2 P2 #3): Opposing aspect-ratio siblings
            //     (3000x32 wide banner + 32x3000 tall strip) MUST use separate
            //     `primary` and `alt` scratch lanes (768 KB total instead of
            //     exploding to a 36 MB 3000x3000 texture!) with 0 warm allocs.
            // -----------------------------------------------------------------
            {
                let mut aspect_cache = FilterGpuCache::new();
                let mut aspect_pool = SimpleTestPool::new();
                let mut st_wide = FilterSurfaceState::default();
                let mut st_tall = FilterSurfaceState::default();
                let src_wide = make_canvas(3000, 32, 8500);
                let src_tall = make_canvas(32, 3000, 8501);
                aspect_pool.begin_frame();
                aspect_cache.begin_frame();
                let tok_ar0 = Arc::new(DeferredFrameCommitToken::new_pending());
                *token_slot.borrow_mut() = Some(Arc::clone(&tok_ar0));
                let ow0 = aspect_cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        &mut st_wide,
                        &src_wide,
                        None,
                        &spec_k0,
                        Some(&mut aspect_pool),
                        false,
                    )
                    .expect("wide")
                    .expect("wide out");
                let ot0 = aspect_cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        &mut st_tall,
                        &src_tall,
                        None,
                        &spec_k0,
                        Some(&mut aspect_pool),
                        false,
                    )
                    .expect("tall")
                    .expect("tall out");
                tok_ar0.mark_committed();
                drop((ow0, ot0));
                assert_eq!(
                    aspect_cache
                        .scratch_pool
                        .ping_a
                        .primary
                        .as_ref()
                        .map(|s| (s.width, s.height)),
                    Some((3000, 32))
                );
                assert_eq!(
                    aspect_cache
                        .scratch_pool
                        .ping_a
                        .alt
                        .as_ref()
                        .map(|s| (s.width, s.height)),
                    Some((32, 3000))
                );
                assert_eq!(
                    aspect_cache.scratch_retained_bytes(),
                    rgba_bytes(3000, 32) + rgba_bytes(32, 3000),
                    "opposing aspects must keep bounded 768 KB total scratch, never 36 MB union"
                );
                let ar_tex_base = pool_stats.borrow().textures;
                let ar_bgs_base = pool_stats.borrow().bind_groups;
                for _ in 0..3 {
                    aspect_pool.begin_frame();
                    aspect_cache.begin_frame();
                    let tok = Arc::new(DeferredFrameCommitToken::new_pending());
                    *token_slot.borrow_mut() = Some(Arc::clone(&tok));
                    let ow = aspect_cache
                        .execute_element_filter_with_pool(
                            &mut factory,
                            &mut st_wide,
                            &src_wide,
                            None,
                            &spec_k0,
                            Some(&mut aspect_pool),
                            false,
                        )
                        .expect("wide warm")
                        .expect("out");
                    let ot = aspect_cache
                        .execute_element_filter_with_pool(
                            &mut factory,
                            &mut st_tall,
                            &src_tall,
                            None,
                            &spec_k0,
                            Some(&mut aspect_pool),
                            false,
                        )
                        .expect("tall warm")
                        .expect("out");
                    tok.mark_committed();
                    drop((ow, ot));
                }
                assert_eq!(pool_stats.borrow().textures, ar_tex_base);
                assert_eq!(pool_stats.borrow().bind_groups, ar_bgs_base);
                aspect_cache.clear();
            }

            // -----------------------------------------------------------------
            // 14. Regression (Round 2 P2 #7): If a later scratch allocation fails
            //     after an earlier slot was replaced, already-replaced scratch
            //     textures MUST still retire in BG -> View -> Texture order
            //     before propagating the error!
            // -----------------------------------------------------------------
            {
                let mut err_cache = FilterGpuCache::new();
                let mut err_pool = SimpleTestPool::new();
                let mut st_culled = FilterSurfaceState::default();
                let mut st_grow = FilterSurfaceState::default();
                let src_small = make_canvas(128, 128, 8600);
                let src_grow = make_canvas(256, 256, 8601);
                err_pool.begin_frame();
                err_cache.begin_frame();
                let tok_e0 = Arc::new(DeferredFrameCommitToken::new_pending());
                *token_slot.borrow_mut() = Some(Arc::clone(&tok_e0));
                let _ = err_cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        &mut st_culled,
                        &src_small,
                        None,
                        &spec_k1,
                        Some(&mut err_pool),
                        false,
                    )
                    .expect("seed k=1 filter");
                tok_e0.mark_committed();
                assert!(
                    st_culled
                        .bg_cache
                        .borrow()
                        .cached_bind_groups
                        .iter()
                        .any(|e| e.scratch_weaks.iter().any(Option::is_some)),
                    "culled sibling must cache BGs referencing downsample/ping_a scratch"
                );
                // On next frame, growing to 256x256 replaces downsample_chain[0] (texture #1)
                // and then tries to replace ping_a (texture #2). Force texture #2 to fail!
                err_pool.begin_frame();
                err_cache.begin_frame();
                let tok_e1 = Arc::new(DeferredFrameCommitToken::new_pending());
                *token_slot.borrow_mut() = Some(Arc::clone(&tok_e1));
                let cur_tex_count = pool_stats.borrow().textures;
                pool_stats.borrow_mut().fail_textures_from = Some(cur_tex_count + 2);
                let res = err_cache.execute_element_filter_with_pool(
                    &mut factory,
                    &mut st_grow,
                    &src_grow,
                    None,
                    &spec_k1,
                    Some(&mut err_pool),
                    false,
                );
                pool_stats.borrow_mut().fail_textures_from = None;
                assert!(res.is_err(), "injected 2nd scratch makeTexture failure must return Err");
                // Already-replaced downsample_chain[0]'s liveness was dropped and swept BEFORE
                // returning Err, so no BG referencing the dead downsample scratch remains alive!
                assert!(
                    st_culled
                        .bg_cache
                        .borrow()
                        .cached_bind_groups
                        .iter()
                        .all(|e| e.all_weaks_alive()),
                    "failed scratch allocation must still retire and sweep already-replaced scratch BGs"
                );
                err_cache.clear();
            }

            // -----------------------------------------------------------------
            // 15. Regression (Round 3 P2 #2): When earlier sibling scratch is
            //     still live this frame (`used_this_frame == true`), a later
            //     filter whose exact source + output + live scratch exceeds
            //     64 MiB MUST be rejected cleanly instead of blowing past cap!
            // -----------------------------------------------------------------
            {
                let mut cap_cache = FilterGpuCache::new();
                let mut cap_pool = SimpleTestPool::new();
                let mut st_blur_2k = FilterSurfaceState::default();
                let mut st_cm_2600 = FilterSurfaceState::default();
                let src_2k = make_canvas(2048, 2048, 8700);
                let src_2600 = make_canvas(2600, 2600, 8701);
                let spec_cm = CssFilterSpec {
                    blur_px: 0.0,
                    color_matrix: ColorMatrix5x4::saturate(0.8),
                    drop_shadow: None,
                    min_decimation_k: 0,
                };
                cap_pool.begin_frame();
                cap_cache.begin_frame();
                let tok_c0 = Arc::new(DeferredFrameCommitToken::new_pending());
                *token_slot.borrow_mut() = Some(Arc::clone(&tok_c0));
                // Sibling 1: 2048x2048 full-res blur -> 16 MiB ping_a live this frame!
                let o1 = cap_cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        &mut st_blur_2k,
                        &src_2k,
                        None,
                        &spec_k0,
                        Some(&mut cap_pool),
                        false,
                    )
                    .expect("2048x2048 k=0 blur fits in 64 MiB")
                    .expect("out");
                // Sibling 2: 2600x2600 color-matrix (27.04 MB src + 27.04 MB out +
                // 16.78 MB live ping_a = 70.86 MB > 64 MiB) MUST return Err!
                let res2 = cap_cache.execute_element_filter_with_pool(
                    &mut factory,
                    &mut st_cm_2600,
                    &src_2600,
                    None,
                    &spec_cm,
                    Some(&mut cap_pool),
                    false,
                );
                assert!(
                    res2.is_err(),
                    "exact output exceeding remaining budget after live same-frame scratch must be rejected"
                );
                tok_c0.mark_committed();
                drop(o1);
                cap_cache.clear();
            }

            // -----------------------------------------------------------------
            // 16. Regression (Bug #2 P1): Exact-size fallback planning MUST
            //     include non-evictable live sibling scratch bytes (`used_this_frame`).
            //     Repro: warm a 1900x1900 full-res drop shadow, then on the next
            //     frame draw the 1900x1900 drop shadow followed by a 2050x2050
            //     full-res blur. Without accounting for live sibling `ping_b`
            //     (14,440,000 B), `plan_set(FILTER_TARGET)` grows `ping_a` to
            //     2624x2624 (27,541,504 B) and then rejects the blur even though
            //     exact backings total 64,870,000 B (< 64 MiB)!
            // -----------------------------------------------------------------
            {
                let mut sib_cache = FilterGpuCache::new();
                let mut sib_pool = SimpleTestPool::new();
                let mut st_ds = FilterSurfaceState::default();
                let mut st_blur = FilterSurfaceState::default();
                let src_1900 = make_canvas(1900, 1900, 8800);
                let src_2050 = make_canvas(2050, 2050, 8801);
                let spec_ds = CssFilterSpec {
                    blur_px: 0.0,
                    color_matrix: ColorMatrix5x4::IDENTITY,
                    drop_shadow: Some(DropShadowSpec {
                        offset_x_px: 2.0,
                        offset_y_px: 2.0,
                        blur_px: 4.0,
                        color: 0xFF00_0000,
                    }),
                    min_decimation_k: 0,
                };
                let spec_blur = CssFilterSpec {
                    blur_px: 4.0,
                    color_matrix: ColorMatrix5x4::IDENTITY,
                    drop_shadow: None,
                    min_decimation_k: 0,
                };

                // Frame 0: warm the 1900x1900 full-res drop shadow (allocates
                // exact 1900x1900 `ping_a` and `ping_b`).
                sib_pool.begin_frame();
                sib_cache.begin_frame();
                let tok_s0 = Arc::new(DeferredFrameCommitToken::new_pending());
                *token_slot.borrow_mut() = Some(Arc::clone(&tok_s0));
                let warm_ds = sib_cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        &mut st_ds,
                        &src_1900,
                        None,
                        &spec_ds,
                        Some(&mut sib_pool),
                        false,
                    )
                    .expect("warm 1900x1900 drop-shadow must succeed")
                    .expect("warm drop-shadow output");
                tok_s0.mark_committed();
                drop(warm_ds);
                assert_eq!(
                    sib_cache
                        .scratch_pool
                        .ping_a
                        .primary
                        .as_ref()
                        .map(|s| (s.width, s.height)),
                    Some((1900, 1900))
                );
                assert_eq!(
                    sib_cache
                        .scratch_pool
                        .ping_b
                        .primary
                        .as_ref()
                        .map(|s| (s.width, s.height)),
                    Some((1900, 1900))
                );

                // Frame 1: draw 1900x1900 drop shadow (marks `ping_b` live this frame)
                // followed by 2050x2050 full-res blur. Exact-size fallback MUST trigger
                // so `ping_a` allocates exact 2050x2050 (NOT 2624x2624), keeping total
                // backings at 64,870,000 B (< 64 MiB), and BOTH filters succeed!
                sib_pool.begin_frame();
                sib_cache.begin_frame();
                let tok_s1 = Arc::new(DeferredFrameCommitToken::new_pending());
                *token_slot.borrow_mut() = Some(Arc::clone(&tok_s1));
                let out_ds = sib_cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        &mut st_ds,
                        &src_1900,
                        None,
                        &spec_ds,
                        Some(&mut sib_pool),
                        false,
                    )
                    .expect("frame 1 1900x1900 drop-shadow must succeed")
                    .expect("frame 1 drop-shadow output");
                let out_blur = sib_cache
                    .execute_element_filter_with_pool(
                        &mut factory,
                        &mut st_blur,
                        &src_2050,
                        None,
                        &spec_blur,
                        Some(&mut sib_pool),
                        false,
                    )
                    .expect("2050x2050 blur after 1900x1900 drop-shadow must fall back to exact scratch and succeed under 64 MiB")
                    .expect("frame 1 blur output");
                assert_eq!(
                    sib_cache
                        .scratch_pool
                        .ping_a
                        .primary
                        .as_ref()
                        .map(|s| (s.width, s.height)),
                    Some((2050, 2050)),
                    "exact-size fallback must allocate exact 2050x2050 ping_a instead of oversized 2624x2624"
                );
                assert_eq!(
                    sib_cache
                        .scratch_pool
                        .ping_b
                        .primary
                        .as_ref()
                        .map(|s| (s.width, s.height)),
                    Some((1900, 1900)),
                    "live sibling ping_b must remain intact"
                );
                let total_live_bytes = rgba_bytes(2050, 2050)
                    + rgba_bytes(out_blur.active_width, out_blur.active_height)
                    + sib_cache.scratch_retained_bytes();
                assert_eq!(total_live_bytes, 64_870_000);
                assert!(
                    total_live_bytes < crate::shader_hook_runner::MAX_SHADER_AGGREGATE_TARGET_BYTES
                );
                tok_s1.mark_committed();
                drop((out_ds, out_blur));
                sib_cache.clear();
            }
        }
    }
}
