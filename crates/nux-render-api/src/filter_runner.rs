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
use std::sync::atomic::AtomicBool;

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
    BucketedTargetDecision, CachedCanvasSampleView, CapacityReusePolicy, DeadCanvasCacheSweeper,
    OreResourceKey, RetainedTarget, SharedCanvasBindGroupRegistry, WeakRenderCanvas,
    apply_retained_target_decision, can_cache_canvas_sample_views, can_cache_deferred_bg,
    deferred_token_live, ensure_ubo_pool, insert_cached_canvas_view, lookup_cached_canvas_view,
    make_ore_bind_group, make_render_target_texture_and_view,
    maybe_sweep_dead_canvas_bind_groups_for_frame, ore_resource_key, plan_bucketed_target,
    prune_cached_canvas_views, register_canvas_bg_sweeper, sweep_dead_canvas_bind_groups,
    sweep_dead_canvas_bind_groups_if_evicted, wrap_canvas_for_sampling,
};
use crate::{
    ColorInt, Factory, GpuCanvasShaderArtifact, GpuCanvasShaderEntrySelection,
    GpuCanvasShaderProfile, GpuCanvasShaderStage, OreContextHandle, RenderCanvasHandle,
    WeakOreContextHandle, stable_ore_weak, weak_ore_matches,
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

const MAX_CACHED_FILTER_CANVAS_VIEWS: usize = 4;
const MAX_CACHED_FILTER_BGS: usize = 24;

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
    commit_token: Option<Arc<AtomicBool>>,
}

impl CachedFilterBgEntry {
    #[inline]
    fn uses_scratch_view(&self) -> bool {
        let slot0_is_scratch = self.canvas_weaks[0].is_none();
        let slot1_is_scratch = self.key.aux_view.is_some() && self.canvas_weaks[1].is_none();
        slot0_is_scratch || slot1_is_scratch
    }

    #[inline]
    fn canvas_weaks_alive(&self) -> bool {
        self.canvas_weaks
            .iter()
            .flatten()
            .all(|w| w.strong_count() > 0)
    }
}

#[derive(Clone)]
struct FilterTexInput {
    view: AnyResourceHandle,
    canvas_weak: Option<WeakRenderCanvas>,
}

impl FilterTexInput {
    #[inline]
    fn scratch(view: AnyResourceHandle) -> Self {
        Self {
            view,
            canvas_weak: None,
        }
    }
}

#[derive(Clone, Copy)]
struct FilterBgCacheCtx<'a> {
    is_recording: bool,
    can_cache_bg: bool,
    can_cache_canvas_views: bool,
    commit_token: Option<&'a Arc<AtomicBool>>,
}

struct ScratchTex {
    // Consumer-before-producer drop order: view drops before underlying texture.
    view: AnyResourceHandle,
    _texture: AnyResourceHandle,
    width: u32,
    height: u32,
    active_width: u32,
    active_height: u32,
    shrink_streak: u16,
}

#[derive(Default)]
struct FilterCanvasBgCache {
    // Consumer-before-producer drop order:
    // 1. Cached bind groups (reference UBOs, scratch views, wrapped canvas views)
    cached_bind_groups: Vec<CachedFilterBgEntry>,
    // 2. Wrapped source/scene canvas sample views (weak-keyed, zero pool pinning)
    cached_canvas_views: Vec<CachedCanvasSampleView>,
}

impl DeadCanvasCacheSweeper for RefCell<FilterCanvasBgCache> {
    fn sweep_dead_canvases(&self) {
        if let Ok(mut cache) = self.try_borrow_mut() {
            // Consumer-before-producer: drop dead-canvas bind groups before wrapped views.
            cache
                .cached_bind_groups
                .retain(|entry| entry.canvas_weaks_alive());
            cache
                .cached_canvas_views
                .retain(|entry| entry.canvas.strong_count() > 0);
        }
    }
}

/// Per-element retained output and intermediate scratch targets for CSS filters.
#[derive(Default)]
pub struct FilterSurfaceState {
    ore: Option<WeakOreContextHandle>,
    ore_format: Option<TextureFormat>,
    resources_commit_token: Option<Arc<AtomicBool>>,
    bg_sweeper_registry: Option<Weak<RefCell<SharedCanvasBindGroupRegistry>>>,
    // Consumer-before-producer drop order:
    // 1. Cached bind groups + wrapped canvas sample views (weakly registered on OreContext)
    bg_cache: Rc<RefCell<FilterCanvasBgCache>>,
    // 2. Retained output target, intermediate scratch textures, and UBO pool
    output: Option<RetainedTarget>,
    downsample_chain: Vec<ScratchTex>,
    ping_a: Option<ScratchTex>,
    ping_b: Option<ScratchTex>,
    shadow_tmp: Option<ScratchTex>,
    ubos: Vec<AnyResourceHandle>,
}

impl FilterSurfaceState {
    pub fn clear(&mut self) {
        {
            let mut bg = self.bg_cache.borrow_mut();
            bg.cached_bind_groups.clear();
            bg.cached_canvas_views.clear();
        }
        self.output = None;
        self.downsample_chain.clear();
        self.ping_a = None;
        self.ping_b = None;
        self.shadow_tmp = None;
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
        current_token: Option<&Arc<AtomicBool>>,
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
            bg.cached_canvas_views.clear();
            return;
        }
        bg.cached_bind_groups.retain(|entry| {
            entry.key.sampler == sampler_key
                && deferred_token_live(entry.commit_token.as_ref(), effective_token)
                && entry.canvas_weaks_alive()
        });
        prune_cached_canvas_views(&mut bg.cached_canvas_views, is_recording, current_token);
    }

    /// Active rendered pixel dimensions inside `state.output`, if allocated.
    pub fn output_active_dimensions(&self) -> Option<(u32, u32)> {
        self.output
            .as_ref()
            .map(|out| (out.active_width, out.active_height))
    }

    /// Backing GPU texture dimensions of `state.output`, if allocated.
    pub fn output_backing_dimensions(&self) -> Option<(u32, u32)> {
        self.output.as_ref().map(|out| (out.width, out.height))
    }

    /// Returns the retained filtered output canvas, if allocated.
    pub fn output_canvas(&self) -> Option<&RenderCanvasHandle> {
        self.output.as_ref().map(|out| &out.canvas)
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

    /// Returns `true` if any intermediate blur/drop-shadow scratch textures are
    /// currently retained.
    pub fn has_scratch(&self) -> bool {
        !self.downsample_chain.is_empty()
            || self.ping_a.is_some()
            || self.ping_b.is_some()
            || self.shadow_tmp.is_some()
    }

    /// Releases intermediate blur/drop-shadow scratch textures while keeping the
    /// retained `output` canvas intact.
    pub fn release_scratch(&mut self) {
        {
            let mut bg = self.bg_cache.borrow_mut();
            bg.cached_bind_groups.clear();
            bg.cached_canvas_views.clear();
        }
        self.downsample_chain.clear();
        self.ping_a = None;
        self.ping_b = None;
        self.shadow_tmp = None;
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

    /// Approximate GPU target bytes currently retained by this filter surface.
    pub fn retained_bytes(&self) -> u64 {
        let mut total = 0u64;
        if let Some(out) = &self.output {
            total = total.saturating_add(u64::from(out.width) * u64::from(out.height) * 4);
        }
        for s in &self.downsample_chain {
            total = total.saturating_add(u64::from(s.width) * u64::from(s.height) * 4);
        }
        if let Some(a) = &self.ping_a {
            total = total.saturating_add(u64::from(a.width) * u64::from(a.height) * 4);
        }
        if let Some(b) = &self.ping_b {
            total = total.saturating_add(u64::from(b.width) * u64::from(b.height) * 4);
        }
        if let Some(s) = &self.shadow_tmp {
            total = total.saturating_add(u64::from(s.width) * u64::from(s.height) * 4);
        }
        total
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
    commit_token: Option<Arc<AtomicBool>>,
}

/// Bounded per-`OreContext` shared cache for the built-in 4-pass `css_filter.rstb`
/// pipelines (at most one compiled entry per `TextureFormat`).
#[derive(Default)]
struct SharedFilterPipelineCache {
    entries: Vec<SharedFilterPipelineEntry>,
}

impl SharedFilterPipelineCache {
    fn prune_abandoned(&mut self, current_token: Option<&Arc<AtomicBool>>) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|e| deferred_token_live(e.commit_token.as_ref(), current_token));
        self.entries.len() != before
    }

    fn get(
        &self,
        format: TextureFormat,
        current_token: Option<&Arc<AtomicBool>>,
    ) -> Option<(Rc<CompiledFilterPipelines>, Option<Arc<AtomicBool>>)> {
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
        commit_token: Option<Arc<AtomicBool>>,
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
    pipelines: Option<Rc<CompiledFilterPipelines>>,
    pipelines_commit_token: Option<Arc<AtomicBool>>,
    pipeline_generation: u64,
}

impl FilterGpuCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        if let Some(ore) = self.ore.as_ref().and_then(std::rc::Weak::upgrade) {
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
    pub fn pipelines_commit_token(&self) -> Option<Arc<AtomicBool>> {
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
        current_token: Option<&Arc<AtomicBool>>,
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
        let Some(pipelines) = self.pipelines.as_ref() else {
            return Ok(None);
        };
        let sampler_key = ore_resource_key(&pipelines.linear_clamp_sampler);
        state.ensure_ore(&ore, target_format);
        state.reconcile_deferred_caches(is_recording, current_token.as_ref(), sampler_key);

        let max_dim = factory
            .canvas_content_host()
            .map_or(4096, |h| h.borrow().max_canvas_dim())
            .max(1);
        let retained_budget = crate::shader_hook_runner::MAX_SHADER_AGGREGATE_TARGET_BYTES
            .saturating_sub(source_backing_bytes);
        if prepare_filter_targets(
            factory,
            &ore,
            state,
            (src_w, src_h),
            shadow_tmp_req,
            &downsample_reqs,
            ping_a_req,
            ping_b_req,
            target_format,
            max_dim,
            retained_budget,
        )? && is_recording
        {
            state.resources_commit_token = current_token.clone();
        }

        let Some(out_target) = state.output.as_ref() else {
            return Ok(None);
        };
        let out_view = out_target.view.clone();
        let out_canvas = out_target.canvas.clone();
        let (out_bw, out_bh) = (out_target.width, out_target.height);

        let (src_input, pending_canvas_view) = resolve_filter_canvas_input(
            &ore,
            state,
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
            let (ds_target_view, ds_target_bw, ds_target_bh) = if has_blur {
                state
                    .shadow_tmp
                    .as_ref()
                    .map(|t| (t.view.clone(), t.width, t.height))
                    .ok_or_else(|| {
                        "css_filter missing drop-shadow intermediate target".to_owned()
                    })?
            } else {
                (out_view.clone(), out_bw, out_bh)
            };

            let (shadow_src_input, sh_uv_rect, sh_uv_bounds) = if let Some(s_sched) = shadow_sched {
                let (view, sh_aw, sh_ah, sh_bw, sh_bh) = run_blur_chain(
                    &ore,
                    pipelines,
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
                (FilterTexInput::scratch(view), r, b)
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
                let ds_input = FilterTexInput::scratch(ds_target_view);
                let _ = run_blur_chain(
                    &ore,
                    pipelines,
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
                pipelines,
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

        let has_cached_canvases = {
            let mut bg = state.bg_cache.borrow_mut();
            if let Some(view) = pending_canvas_view {
                insert_cached_canvas_view(
                    &mut bg.cached_canvas_views,
                    MAX_CACHED_FILTER_CANVAS_VIEWS,
                    source_canvas,
                    view,
                    bg_ctx.commit_token.cloned(),
                );
            }
            !bg.cached_canvas_views.is_empty()
                || bg
                    .cached_bind_groups
                    .iter()
                    .any(|e| e.canvas_weaks.iter().any(Option::is_some))
        };
        if has_cached_canvases {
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
        let Some(pipelines) = self.pipelines.as_ref() else {
            return Ok(None);
        };
        let sampler_key = ore_resource_key(&pipelines.linear_clamp_sampler);
        state.ensure_ore(&ore, target_format);
        state.reconcile_deferred_caches(is_recording, current_token.as_ref(), sampler_key);

        let max_dim = factory
            .canvas_content_host()
            .map_or(4096, |h| h.borrow().max_canvas_dim())
            .max(1);
        if prepare_filter_targets(
            factory,
            &ore,
            state,
            (final_w, final_h),
            None,
            &downsample_reqs,
            ping_a_req,
            None,
            target_format,
            max_dim,
            crate::shader_hook_runner::MAX_SHADER_AGGREGATE_TARGET_BYTES,
        )? && is_recording
        {
            state.resources_commit_token = current_token.clone();
        }

        let Some(out_target) = state.output.as_ref() else {
            return Ok(None);
        };
        let out_view = out_target.view.clone();
        let out_canvas = out_target.canvas.clone();
        let (out_bw, out_bh) = (out_target.width, out_target.height);
        let (src_input, pending_canvas_view) = resolve_filter_canvas_input(
            &ore,
            state,
            scene_canvas,
            bg_ctx,
            "backdrop_filter failed to wrap scene canvas",
        )?;

        let mut ubo_cursor = 0usize;
        if let Some(sched) = schedule {
            let cm_opt = has_cm.then_some(spec.color_matrix);
            let _ = run_blur_chain(
                &ore,
                pipelines,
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

        let has_cached_canvases = {
            let mut bg = state.bg_cache.borrow_mut();
            if let Some(view) = pending_canvas_view {
                insert_cached_canvas_view(
                    &mut bg.cached_canvas_views,
                    MAX_CACHED_FILTER_CANVAS_VIEWS,
                    scene_canvas,
                    view,
                    bg_ctx.commit_token.cloned(),
                );
            }
            !bg.cached_canvas_views.is_empty()
                || bg
                    .cached_bind_groups
                    .iter()
                    .any(|e| e.canvas_weaks.iter().any(Option::is_some))
        };
        if has_cached_canvases {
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
    state: &mut FilterSurfaceState,
    canvas: &RenderCanvasHandle,
    bg_ctx: FilterBgCacheCtx<'_>,
    err_msg: &str,
) -> Result<(FilterTexInput, Option<AnyResourceHandle>), String> {
    if bg_ctx.can_cache_canvas_views
        && let Some(hit) = lookup_cached_canvas_view(
            &mut state.bg_cache.borrow_mut().cached_canvas_views,
            canvas,
            bg_ctx.is_recording,
        )
    {
        return Ok((
            FilterTexInput {
                view: hit,
                canvas_weak: Some(Rc::downgrade(canvas)),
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
        },
        pending,
    ))
}

/// Executes the iOS-style decimation pyramid + horizontal & vertical separable
/// Gaussian blur (with optional fused 5x4 color matrix on the vertical pass)
/// using targets pre-planned for the frame by [`prepare_filter_targets`].
/// Writes into `dest` (`(view, active_w, active_h, backing_w, backing_h)`) if
/// provided, or into `state.ping_b`, returning `(view, active_w, active_h, backing_w, backing_h)`.
#[allow(clippy::too_many_arguments)]
fn run_blur_chain(
    ore: &OreContextHandle,
    pipelines: &CompiledFilterPipelines,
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
) -> Result<(AnyResourceHandle, u32, u32, u32, u32), String> {
    let k = schedule.decimation_k as usize;

    // 1. Power-of-2 tent/box decimation pyramid (crops ROI directly on pass 0).
    let mut cur_input = src_input.clone();
    let mut cur_w = roi_w.max(1);
    let mut cur_h = roi_h.max(1);
    let mut cur_uv_rect = roi_uv;

    if k > 0 {
        let target_dims = build_downsample_dims(cur_w, cur_h, k);
        for (level, &(dw, dh)) in target_dims.iter().enumerate() {
            let (dst_view, dst_bw, dst_bh) = state
                .downsample_chain
                .get(level)
                .map(|t| (t.view.clone(), t.width, t.height))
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
            cur_input = FilterTexInput::scratch(dst_view);
            cur_w = dw;
            cur_h = dh;
            let (next_uv_rect, _) = subrect_uv_and_bounds(dw, dh, dst_bw, dst_bh);
            cur_uv_rect = next_uv_rect;
        }
    }

    // 2. Horizontal separable Gaussian pass -> `state.ping_a` at active `(cur_w, cur_h)`.
    let (ping_a_view, ping_a_bw, ping_a_bh) = state
        .ping_a
        .as_ref()
        .map(|t| (t.view.clone(), t.width, t.height))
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
    let (final_view, final_aw, final_ah, final_bw, final_bh) =
        if let Some((dst, aw, ah, bw, bh)) = dest {
            (dst.clone(), aw, ah, bw, bh)
        } else {
            state
                .ping_b
                .as_ref()
                .map(|t| (t.view.clone(), cur_w, cur_h, t.width, t.height))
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
    let ping_a_input = FilterTexInput::scratch(ping_a_view);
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

    Ok((final_view, final_aw, final_ah, final_bw, final_bh))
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
        if entry.canvas_weaks.iter().any(Option::is_some) {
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

/// Plans and ensures all retained GPU targets for one filter invocation once per
/// frame while strictly enforcing `retained_budget` across actual backing sizes
/// (both growth and reuse), falling back to exact active dimensions whenever
/// bucketed headroom would exceed `retained_budget`.
#[allow(clippy::too_many_arguments)]
fn prepare_filter_targets(
    factory: &mut dyn Factory,
    ore: &OreContextHandle,
    state: &mut FilterSurfaceState,
    output_req: (u32, u32),
    shadow_tmp_req: Option<(u32, u32)>,
    downsample_reqs: &[(u32, u32)],
    ping_a_req: Option<(u32, u32)>,
    ping_b_req: Option<(u32, u32)>,
    format: TextureFormat,
    max_dim: u32,
    retained_budget: u64,
) -> Result<bool, String> {
    // Drop scratch-referencing cached bind groups BEFORE releasing unused
    // scratch targets (consumer-before-producer drop order).
    let dropping_unused_scratch = state.downsample_chain.len() > downsample_reqs.len()
        || (shadow_tmp_req.is_none() && state.shadow_tmp.is_some())
        || (ping_a_req.is_none() && state.ping_a.is_some())
        || (ping_b_req.is_none() && state.ping_b.is_some());
    if dropping_unused_scratch {
        state
            .bg_cache
            .borrow_mut()
            .cached_bind_groups
            .retain(|entry| !entry.uses_scratch_view());
    }

    // Release unused scratch targets first so disabling blur/drop-shadow or
    // lowering decimation depth reclaims VRAM before allocating replacements.
    state.downsample_chain.truncate(downsample_reqs.len());
    if shadow_tmp_req.is_none() {
        state.shadow_tmp = None;
    }
    if ping_a_req.is_none() {
        state.ping_a = None;
    }
    if ping_b_req.is_none() {
        state.ping_b = None;
    }

    let output_prev = state.output.as_ref().map(|t| {
        (
            t.width,
            t.height,
            t.active_width,
            t.active_height,
            t.shrink_streak,
        )
    });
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
    let shadow_prev = scratch_prev(state.shadow_tmp.as_ref());
    let ping_a_prev = scratch_prev(state.ping_a.as_ref());
    let ping_b_prev = scratch_prev(state.ping_b.as_ref());

    let plan_set = |policy: Option<CapacityReusePolicy>| {
        let out_dec = plan_bucketed_target(
            output_prev,
            output_req.0,
            output_req.1,
            max_dim,
            retained_budget,
            policy,
        );
        let mut total_bytes = planned_backing_bytes(output_prev, out_dec);

        let shadow_dec = shadow_tmp_req.map(|(w, h)| {
            let d = plan_bucketed_target(shadow_prev, w, h, max_dim, retained_budget, policy);
            total_bytes = total_bytes.saturating_add(planned_backing_bytes(shadow_prev, d));
            d
        });

        let mut ds_decs = Vec::with_capacity(downsample_reqs.len());
        for (level, &(w, h)) in downsample_reqs.iter().enumerate() {
            let prev = scratch_prev(state.downsample_chain.get(level));
            let d = plan_bucketed_target(prev, w, h, max_dim, retained_budget, policy);
            total_bytes = total_bytes.saturating_add(planned_backing_bytes(prev, d));
            ds_decs.push(d);
        }

        let ping_a_dec = ping_a_req.map(|(w, h)| {
            let d = plan_bucketed_target(ping_a_prev, w, h, max_dim, retained_budget, policy);
            total_bytes = total_bytes.saturating_add(planned_backing_bytes(ping_a_prev, d));
            d
        });

        let ping_b_dec = ping_b_req.map(|(w, h)| {
            let d = plan_bucketed_target(ping_b_prev, w, h, max_dim, retained_budget, policy);
            total_bytes = total_bytes.saturating_add(planned_backing_bytes(ping_b_prev, d));
            d
        });

        (out_dec, shadow_dec, ds_decs, ping_a_dec, ping_b_dec, total_bytes)
    };

    let mut plan = plan_set(Some(CapacityReusePolicy::FILTER_TARGET));
    if plan.5 > retained_budget {
        // Bucketed headroom or oversized reused backings would push live GPU
        // memory over the unified 64 MiB budget; fall back cleanly to exact sizes.
        plan = plan_set(None);
    }
    let (out_dec, shadow_dec, ds_decs, ping_a_dec, ping_b_dec, _) = plan;

    let reallocating_existing_scratch = matches!(
        (state.shadow_tmp.is_some(), shadow_dec),
        (true, Some(BucketedTargetDecision::Allocate { .. }))
    ) || matches!(
        (state.ping_a.is_some(), ping_a_dec),
        (true, Some(BucketedTargetDecision::Allocate { .. }))
    ) || matches!(
        (state.ping_b.is_some(), ping_b_dec),
        (true, Some(BucketedTargetDecision::Allocate { .. }))
    ) || ds_decs
        .iter()
        .take(state.downsample_chain.len())
        .any(|d| matches!(d, BucketedTargetDecision::Allocate { .. }));
    if reallocating_existing_scratch {
        state
            .bg_cache
            .borrow_mut()
            .cached_bind_groups
            .retain(|entry| !entry.uses_scratch_view());
    }

    let mut allocated_any = apply_retained_target_decision(
        factory,
        ore,
        &mut state.output,
        output_req.0,
        output_req.1,
        out_dec,
    )?;

    let mut ctx = ore.borrow_mut();
    if let (Some((w, h)), Some(dec)) = (shadow_tmp_req, shadow_dec)
        && apply_scratch_decision(&mut *ctx, &mut state.shadow_tmp, w, h, dec, format)?
    {
        allocated_any = true;
    }
    for (level, (&(w, h), &dec)) in downsample_reqs.iter().zip(ds_decs.iter()).enumerate() {
        let req_w = w.max(1);
        let req_h = h.max(1);
        if let Some(existing) = state.downsample_chain.get_mut(level) {
            match dec {
                BucketedTargetDecision::Reuse { new_shrink_streak } => {
                    existing.active_width = req_w;
                    existing.active_height = req_h;
                    existing.shrink_streak = new_shrink_streak;
                }
                BucketedTargetDecision::Allocate {
                    backing_w,
                    backing_h,
                } => {
                    *existing = match make_scratch_tex(
                        &mut *ctx, backing_w, backing_h, req_w, req_h, format,
                    ) {
                        Ok(t) => t,
                        Err(_) if backing_w != req_w || backing_h != req_h => {
                            make_scratch_tex(&mut *ctx, req_w, req_h, req_w, req_h, format)?
                        }
                        Err(e) => return Err(e),
                    };
                    allocated_any = true;
                }
            }
        } else {
            let (bw, bh) = match dec {
                BucketedTargetDecision::Allocate {
                    backing_w,
                    backing_h,
                } => (backing_w, backing_h),
                BucketedTargetDecision::Reuse { .. } => (req_w, req_h),
            };
            let tex = match make_scratch_tex(&mut *ctx, bw, bh, req_w, req_h, format) {
                Ok(t) => t,
                Err(_) if bw != req_w || bh != req_h => {
                    make_scratch_tex(&mut *ctx, req_w, req_h, req_w, req_h, format)?
                }
                Err(e) => return Err(e),
            };
            state.downsample_chain.push(tex);
            allocated_any = true;
        }
    }
    if let (Some((w, h)), Some(dec)) = (ping_a_req, ping_a_dec)
        && apply_scratch_decision(&mut *ctx, &mut state.ping_a, w, h, dec, format)?
    {
        allocated_any = true;
    }
    if let (Some((w, h)), Some(dec)) = (ping_b_req, ping_b_dec)
        && apply_scratch_decision(&mut *ctx, &mut state.ping_b, w, h, dec, format)?
    {
        allocated_any = true;
    }
    Ok(allocated_any)
}

fn apply_scratch_decision(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<ScratchTex>,
    width: u32,
    height: u32,
    decision: BucketedTargetDecision,
    format: TextureFormat,
) -> Result<bool, String> {
    let req_w = width.max(1);
    let req_h = height.max(1);
    match decision {
        BucketedTargetDecision::Reuse { new_shrink_streak } => {
            if let Some(s) = slot.as_mut() {
                s.active_width = req_w;
                s.active_height = req_h;
                s.shrink_streak = new_shrink_streak;
                return Ok(false);
            }
        }
        BucketedTargetDecision::Allocate {
            backing_w,
            backing_h,
        } => {
            let tex = match make_scratch_tex(ctx, backing_w, backing_h, req_w, req_h, format) {
                Ok(t) => t,
                Err(_) if backing_w != req_w || backing_h != req_h => {
                    make_scratch_tex(ctx, req_w, req_h, req_w, req_h, format)?
                }
                Err(e) => return Err(e),
            };
            *slot = Some(tex);
            return Ok(true);
        }
    }
    Err("css_filter scratch reuse missed existing slot".to_owned())
}

fn make_scratch_tex(
    ctx: &mut dyn ContextApi,
    backing_w: u32,
    backing_h: u32,
    active_w: u32,
    active_h: u32,
    format: TextureFormat,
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
        view,
        _texture: tex,
        width: bw,
        height: bh,
        active_width: aw,
        active_height: ah,
        shrink_streak: 0,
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
        use std::sync::atomic::Ordering;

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
        let tok0 = Arc::new(AtomicBool::new(false));
        let _ = route1_cache.ensure_pipelines(&ore, Some(&tok0)).expect("tok0");
        let pipes_after_tok0 = pipes.get();
        assert_eq!(pipes_after_tok0, 8, "switching to deferred token compiles deferred handles");

        // Abandon tok0 (stays false); retry with tok1 MUST recompile!
        let tok1 = Arc::new(AtomicBool::new(false));
        let _ = route1_cache.ensure_pipelines(&ore, Some(&tok1)).expect("tok1");
        assert_eq!(pipes.get(), 12, "abandoned deferred frame must recompile filter pipelines");

        // Commit tok1 -> Route 2 on Frame 2 (tok2) hits shared cache with 0 compiles!
        tok1.store(true, Ordering::Release);
        let tok2 = Arc::new(AtomicBool::new(false));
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
        use std::sync::atomic::Ordering;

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
            draws: Rc<Cell<usize>>,
            next_id: u32,
            last_canvas_tex_id: u32,
            last_canvas_view_id: u32,
            last_bg_id: u32,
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
            token: Rc<RefCell<Option<Arc<AtomicBool>>>>,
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
            fn deferred_frame_commit_token(&self) -> Option<Arc<AtomicBool>> {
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
        let token_slot: Rc<RefCell<Option<Arc<AtomicBool>>>> = Rc::new(RefCell::new(None));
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
            assert!(state.bg_cache.borrow().cached_canvas_views.is_empty());

            // 2. Cold Frame 0 with commit token: wraps src_a once and creates pass BGs.
            let tok0 = Arc::new(AtomicBool::new(false));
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
            let tok1 = Arc::new(AtomicBool::new(false));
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
            tok1.store(true, Ordering::Release);
            let bgs_warm_base = stats.borrow().bind_groups;
            let wraps_warm_base = stats.borrow().wrap_canvas_sample;
            let draws_warm_base = stats.borrow().draws.get();
            for _ in 0..4 {
                let tok_w = Arc::new(AtomicBool::new(false));
                *token_slot.borrow_mut() = Some(Arc::clone(&tok_w));
                let _ = cache
                    .execute_element_filter(&mut factory, &mut state, &src_a, None, &blur_shadow_spec)
                    .expect("warm frame");
                tok_w.store(true, Ordering::Release);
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
            let tok_resize = Arc::new(AtomicBool::new(false));
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_resize));
            let _ = cache
                .execute_element_filter(&mut factory, &mut state, &src_b, None, &blur_shadow_spec)
                .expect("resized f");
            tok_resize.store(true, Ordering::Release);
            assert!(
                stats.borrow().bind_groups > bgs_warm_base,
                "resized/replaced source canvas must rebuild BindGroups cleanly"
            );
            drop(src_a);
            let tok_after_drop = Arc::new(AtomicBool::new(false));
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_after_drop));
            let bgs_before_b_warm = stats.borrow().bind_groups;
            let _ = cache
                .execute_element_filter(&mut factory, &mut state, &src_b, None, &blur_shadow_spec)
                .expect("warm src_b");
            tok_after_drop.store(true, Ordering::Release);
            assert_eq!(
                stats.borrow().bind_groups,
                bgs_before_b_warm,
                "warm frame after pruning dropped canvas must hit src_b cache with 0 BGs"
            );
            assert_eq!(
                state.bg_cache.borrow().cached_canvas_views.len(),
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
            let tok_c0 = Arc::new(AtomicBool::new(false));
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_c0));
            let _ = cache
                .execute_element_filter(&mut factory, &mut culled_state, &culled_src, None, &cm_only)
                .expect("culled filter f0");
            tok_c0.store(true, Ordering::Release);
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
            assert!(culled_state.bg_cache.borrow().cached_canvas_views.is_empty());

            // Also verify auto-sweep when a sibling filter executes on the next frame!
            let culled_src2 = make_canvas(96, 96, 1502);
            let tok_c1 = Arc::new(AtomicBool::new(false));
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_c1));
            let _ = cache
                .execute_element_filter(&mut factory, &mut culled_state, &culled_src2, None, &cm_only)
                .expect("culled filter f1");
            tok_c1.store(true, Ordering::Release);
            let (culled_bg_id2, culled_view_id2, culled_tex_id2) = {
                let s = stats.borrow();
                (s.last_bg_id, s.last_canvas_view_id, s.last_canvas_tex_id)
            };
            let _ = drop_stream.take_destroyed_handles();
            drop(culled_src2);
            let tok_sib = Arc::new(AtomicBool::new(false));
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_sib));
            let _ = cache
                .execute_element_filter(&mut factory, &mut state, &src_b, None, &blur_shadow_spec)
                .expect("sibling filter");
            tok_sib.store(true, Ordering::Release);
            let destroyed2 = drop_stream.take_destroyed_handles();
            assert!(
                destroyed2.contains(&culled_bg_id2)
                    && destroyed2.contains(&culled_view_id2)
                    && destroyed2.contains(&culled_tex_id2),
                "sibling filter on next frame must auto-sweep culled filter surface's dead canvas backing"
            );

            // 7. Strict LRU bounds under churn (30 distinct canvases) + clean scratch/teardown drop!
            let mut live_canvases = Vec::new();
            for i in 0..30usize {
                let c = make_canvas(64, 64, 2000 + i);
                let tok = Arc::new(AtomicBool::new(false));
                *token_slot.borrow_mut() = Some(Arc::clone(&tok));
                let _ = cache
                    .execute_element_filter(&mut factory, &mut state, &c, None, &cm_only)
                    .expect("churn");
                tok.store(true, Ordering::Release);
                live_canvases.push(c);
                assert!(state.bg_cache.borrow().cached_canvas_views.len() <= MAX_CACHED_FILTER_CANVAS_VIEWS);
                assert!(state.bg_cache.borrow().cached_bind_groups.len() <= MAX_CACHED_FILTER_BGS);
            }
            state.release_scratch();
            assert!(state.bg_cache.borrow().cached_bind_groups.is_empty());
            assert!(state.bg_cache.borrow().cached_canvas_views.is_empty());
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
            let tok_vk0 = Arc::new(AtomicBool::new(false));
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_vk0));
            let _ = vk_cache
                .execute_element_filter(&mut factory, &mut vk_state, &vk_src, None, &blur_only)
                .expect("vk f0");
            tok_vk0.store(true, Ordering::Release);
            let vk_bgs_f0 = vk_stats.borrow().bind_groups;
            let vk_wraps_f0 = vk_stats.borrow().wrap_canvas_sample;
            assert!(vk_bgs_f0 >= 3, "blur k>=1 uses >=3 passes");
            assert!(vk_state.bg_cache.borrow().cached_canvas_views.is_empty());

            let tok_vk1 = Arc::new(AtomicBool::new(false));
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_vk1));
            let _ = vk_cache
                .execute_element_filter(&mut factory, &mut vk_state, &vk_src, None, &blur_only)
                .expect("vk f1");
            tok_vk1.store(true, Ordering::Release);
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
    }
}
