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

use std::rc::Rc;

use nux_ore_metal::bind_group_layout::{bindingMapForEntries, makeBindGroupLayoutFromBindingMap};
use nux_ore_metal::context::ContextApi;
use nux_ore_metal::gpu_resource::AnyResourceHandle;
use nux_ore_metal::ore_cmd::ore_deferred_render_pass::beginRecordedRenderPass;
use nux_ore_metal::types::{
    BindGroupDesc, BlendState, BufferDesc, BufferUsage, ClearColor, ColorAttachment,
    ColorTargetState, ColorWriteMask, CullMode, DepthStencilAttachment, DepthStencilState,
    FaceWinding, Filter, LoadOp, PipelineDesc, PrimitiveTopology, RenderPassDesc, SampEntry,
    SamplerDesc, StoreOp, TexEntry, TextureAspect, TextureDesc, TextureFormat, TextureViewDesc,
    TextureViewDimension, UBOEntry, WrapMode,
};
use sha2::{Digest, Sha256};

use crate::authored_ore_shader::{ExactGpuCanvasShaderOccurrence, profile_for_target};
use crate::shader_hook_runner::{RetainedTarget, decode_hook_artifact, ensure_retained_target};
use crate::{
    ColorInt, Factory, GpuCanvasShaderArtifact, GpuCanvasShaderEntrySelection,
    GpuCanvasShaderProfile, GpuCanvasShaderProvenance, GpuCanvasShaderStage, OreContextHandle,
    RenderCanvasHandle, canvas_texture_info,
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
    0x22, 0xce, 0xd7, 0xfe, 0x83, 0x75, 0xa3, 0x80, 0xb2, 0xaa, 0xe4, 0xb1, 0x50, 0x8b, 0xe9, 0x4a,
    0x29, 0x4e, 0x90, 0x3c, 0x4d, 0x83, 0xbe, 0x90, 0xa0, 0x5b, 0x94, 0x6b, 0x60, 0x0b, 0xdc, 0x2d,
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
    0xaa, 0xf9, 0x6f, 0x6f, 0xb6, 0x6f, 0xe6, 0x43, 0xd4, 0x55, 0x9f, 0xf4, 0xcf, 0xf8, 0xac, 0x4a,
    0xb7, 0xee, 0x53, 0x98, 0xe3, 0x7a, 0xcc, 0x07, 0x1c, 0x8f, 0x91, 0x02, 0x83, 0x68, 0x96, 0x60,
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
    0x06, 0x67, 0x4b, 0x2f, 0x73, 0x64, 0xab, 0xaa, 0xce, 0x3e, 0x2c, 0x06, 0xf4, 0x37, 0x93, 0x6e,
    0x7c, 0xaf, 0x7c, 0x37, 0xbc, 0xc7, 0xa5, 0xc5, 0x7b, 0x1d, 0x16, 0xee, 0x08, 0xb4, 0xac, 0x2e,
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
    0x84, 0x0d, 0x20, 0xde, 0xdc, 0x6b, 0x52, 0xcf, 0xbe, 0x34, 0x5c, 0xdb, 0x35, 0xbc, 0x8b, 0xa5,
    0x1b, 0x92, 0xbb, 0x5b, 0x82, 0xe1, 0xce, 0xb1, 0x62, 0x97, 0xb3, 0x9a, 0x99, 0x3c, 0xfc, 0x5a,
];
const BUILTIN_CSS_FILTER_APPLE_METAL_SHA256: [u8; 32] = [
    0x72, 0xfd, 0x34, 0x70, 0x18, 0xc7, 0x25, 0xc2, 0x4c, 0x90, 0xb2, 0x76, 0xbb, 0xbe, 0x82, 0xe3,
    0x3c, 0x69, 0x3f, 0x89, 0xfd, 0xbd, 0x94, 0x2a, 0x26, 0x1f, 0xb8, 0x33, 0xd2, 0x5e, 0x87, 0xdd,
];
const BUILTIN_CSS_FILTER_ANDROID_VULKAN_SHA256: [u8; 32] = [
    0x81, 0x22, 0x40, 0x8b, 0x5e, 0x02, 0x5b, 0xaa, 0x96, 0xa1, 0xb6, 0x9c, 0xab, 0x9a, 0x8c, 0x94,
    0xc8, 0x3f, 0xc4, 0x49, 0x15, 0x0c, 0x25, 0xb0, 0x0b, 0xc1, 0xe8, 0x75, 0x0f, 0x54, 0x24, 0x82,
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
    let digest: [u8; 32] = Sha256::digest(rstb_bytes).into();
    let provenance = if digest == BUILTIN_CSS_FILTER_FULL_SHA256
        || digest == BUILTIN_CSS_FILTER_APPLE_METAL_SHA256
        || digest == BUILTIN_CSS_FILTER_ANDROID_VULKAN_SHA256
    {
        Some(GpuCanvasShaderProvenance {
            artifact_size: rstb_bytes.len() as u64,
            artifact_sha256: digest,
        })
    } else {
        None
    };
    decode_hook_artifact(FILTER_SHADER_ASSET_ID, rstb_bytes, provenance, profile)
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

struct ScratchTex {
    _texture: AnyResourceHandle,
    view: AnyResourceHandle,
    width: u32,
    height: u32,
}

/// Per-element retained output and intermediate scratch targets for CSS filters.
#[derive(Default)]
pub struct FilterSurfaceState {
    ore_key: Option<(usize, TextureFormat)>,
    output: Option<RetainedTarget>,
    downsample_chain: Vec<ScratchTex>,
    ping_a: Option<ScratchTex>,
    ping_b: Option<ScratchTex>,
    shadow_tmp: Option<ScratchTex>,
    ubos: Vec<AnyResourceHandle>,
}

impl FilterSurfaceState {
    pub fn clear(&mut self) {
        self.ore_key = None;
        self.output = None;
        self.downsample_chain.clear();
        self.ping_a = None;
        self.ping_b = None;
        self.shadow_tmp = None;
        self.ubos.clear();
    }

    fn ensure_ore_key(&mut self, key: (usize, TextureFormat)) {
        if self.ore_key != Some(key) {
            self.clear();
            self.ore_key = Some(key);
        }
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

/// Shared ORE pipeline cache for all built-in CSS `filter:` and `backdrop-filter:`
/// passes in a scene. Compiled once per GPU device/factory.
#[derive(Default)]
pub struct FilterGpuCache {
    pipelines: Option<CompiledFilterPipelines>,
}

impl FilterGpuCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.pipelines = None;
    }

    fn ensure_pipelines(
        &mut self,
        ore: &OreContextHandle,
    ) -> Result<(usize, TextureFormat), String> {
        let ore_ptr = Rc::as_ptr(ore) as *const () as usize;
        let (profile, target_format) = {
            let ctx = ore.borrow();
            (
                profile_for_target(ctx.shaderTarget()),
                ctx.canvasTargetFormat(),
            )
        };
        let key = (ore_ptr, target_format);
        if self.pipelines.as_ref().is_some_and(|p| p.ore_key == key) {
            return Ok(key);
        }
        self.pipelines = Some(compile_filter_pipelines(ore, key, profile, target_format)?);
        Ok(key)
    }

    /// Executes an element CSS `filter:` chain (`blur`, `drop-shadow`, and/or
    /// `5x4` color matrix) reading from `source_canvas` and writing the filtered
    /// output into `state.output`.
    ///
    /// Returns `Ok(Some(output_canvas))` on live ORE factories, or `Ok(None)`
    /// cleanly on headless/recording factories (`factory.ore().is_none()`).
    pub fn execute_element_filter(
        &mut self,
        factory: &mut dyn Factory,
        state: &mut FilterSurfaceState,
        source_canvas: &RenderCanvasHandle,
        spec: &CssFilterSpec,
    ) -> Result<Option<RenderCanvasHandle>, String> {
        if !spec.is_active() {
            return Ok(None);
        }
        let (src_w, src_h) = {
            let c = source_canvas.borrow();
            (c.width(), c.height())
        };
        if src_w == 0 || src_h == 0 {
            return Ok(None);
        }
        let Some(ore) = factory.ore() else {
            return Ok(None);
        };
        // Preflight aggregate GPU target bytes (output + blur chain + optional shadow
        // intermediate) against the unified 64 MiB shader-target cap so extreme 4K
        // captures degrade gracefully instead of over-allocating VRAM.
        let est_bytes = estimate_element_filter_bytes(src_w, src_h, spec);
        if est_bytes > crate::shader_hook_runner::MAX_SHADER_AGGREGATE_TARGET_BYTES {
            return Err(format!(
                "css_filter target allocation ({est_bytes} bytes) exceeds {} byte budget",
                crate::shader_hook_runner::MAX_SHADER_AGGREGATE_TARGET_BYTES
            ));
        }
        let ore_key = self.ensure_pipelines(&ore)?;
        state.ensure_ore_key(ore_key);
        ensure_retained_target(factory, &ore, &mut state.output, src_w, src_h)?;

        let Some(pipelines) = self.pipelines.as_ref() else {
            return Ok(None);
        };
        let Some(out_target) = state.output.as_ref() else {
            return Ok(None);
        };
        let out_view = out_target.view.clone();
        let out_canvas = out_target.canvas.clone();

        let target_format = ore.borrow().canvasTargetFormat();
        let src_view = {
            let mut ctx = ore.borrow_mut();
            wrap_canvas_for_sampling(&mut *ctx, source_canvas)
                .ok_or_else(|| "css_filter failed to wrap source canvas".to_owned())?
        };

        let mut ubo_cursor = 0usize;
        let has_blur = spec.blur_px.is_finite() && spec.blur_px > 0.01;
        let has_cm = !spec.color_matrix.is_identity();
        let shadow = spec.drop_shadow.filter(|s| s.is_active());

        // Step 1: If drop-shadow is active, blur source alpha (or use sharp source if shadow.blur == 0)
        // and composite tinted shadow under sharp source.
        // If blur or color-matrix also follows (or stands alone), chain cleanly into `out_view`.
        if let Some(ds) = shadow {
            let ds_target_view = if has_blur {
                let mut ctx = ore.borrow_mut();
                ensure_scratch_tex(
                    &mut *ctx,
                    &mut state.shadow_tmp,
                    src_w,
                    src_h,
                    target_format,
                )?;
                state
                    .shadow_tmp
                    .as_ref()
                    .map(|t| t.view.clone())
                    .ok_or_else(|| {
                        "css_filter missing drop-shadow intermediate target".to_owned()
                    })?
            } else {
                out_view.clone()
            };

            let shadow_src_view = if ds.blur_px.is_finite() && ds.blur_px > 0.01 {
                run_blur_chain(
                    &ore,
                    pipelines,
                    state,
                    &mut ubo_cursor,
                    &src_view,
                    src_w,
                    src_h,
                    [0.0, 0.0, 1.0, 1.0],
                    ds.blur_px,
                    spec.min_decimation_k,
                    None,
                    target_format,
                    None,
                )?
            } else {
                src_view.clone()
            };

            let (sa, sr, sg, sb) = unpack_argb_straight(ds.color);
            let dx_uv = ds.offset_x_px / src_w.max(1) as f32;
            let dy_uv = ds.offset_y_px / src_h.max(1) as f32;
            let half_u = 0.5 / src_w.max(1) as f32;
            let half_v = 0.5 / src_h.max(1) as f32;
            let fuse_cm_now = !has_blur && has_cm;
            let final_ds_target = if !has_blur {
                out_view.clone()
            } else {
                ds_target_view
            };
            let ubo_data = FilterUniformData {
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                uv_bounds: [half_u, half_v, 1.0 - half_u, 1.0 - half_v],
                pass_info: [0.0, 0.0, 0.0, if fuse_cm_now { 1.0 } else { 0.0 }],
                tap_weights_a: [1.0, 0.0, 0.0, 0.0],
                tap_weights_b: [0.0; 4],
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
                &shadow_src_view,
                &src_view,
                &final_ds_target,
                &ubo_data,
            )?;

            if has_blur {
                let cm_opt = has_cm.then_some(spec.color_matrix);
                run_blur_chain(
                    &ore,
                    pipelines,
                    state,
                    &mut ubo_cursor,
                    &final_ds_target,
                    src_w,
                    src_h,
                    [0.0, 0.0, 1.0, 1.0],
                    spec.blur_px,
                    spec.min_decimation_k,
                    cm_opt,
                    target_format,
                    Some(&out_view),
                )?;
            }
        } else if has_blur {
            let cm_opt = has_cm.then_some(spec.color_matrix);
            run_blur_chain(
                &ore,
                pipelines,
                state,
                &mut ubo_cursor,
                &src_view,
                src_w,
                src_h,
                [0.0, 0.0, 1.0, 1.0],
                spec.blur_px,
                spec.min_decimation_k,
                cm_opt,
                target_format,
                Some(&out_view),
            )?;
        } else if has_cm {
            let half_u = 0.5 / src_w.max(1) as f32;
            let half_v = 0.5 / src_h.max(1) as f32;
            let ubo_data = FilterUniformData {
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                uv_bounds: [half_u, half_v, 1.0 - half_u, 1.0 - half_v],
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
                &src_view,
                &out_view,
                &ubo_data,
            )?;
        }

        factory.scrub_state_after_ore();
        Ok(Some(out_canvas))
    }

    /// Executes a `backdrop-filter:` pass reading `spec.roi_uv` from `scene_canvas`
    /// and writing the blurred + color-matrixed result into a compact target of
    /// `(out_w, out_h)` device pixels.
    pub fn execute_backdrop_filter(
        &mut self,
        factory: &mut dyn Factory,
        state: &mut FilterSurfaceState,
        scene_canvas: &RenderCanvasHandle,
        out_w: u32,
        out_h: u32,
        spec: &BackdropFilterSpec,
    ) -> Result<Option<RenderCanvasHandle>, String> {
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
        let ore_key = self.ensure_pipelines(&ore)?;
        state.ensure_ore_key(ore_key);

        let has_blur = spec.blur_px.is_finite() && spec.blur_px > 0.01;
        let has_cm = !spec.color_matrix.is_identity();
        let schedule = if has_blur {
            Some(plan_gaussian_schedule(spec.blur_px, spec.min_decimation_k))
        } else {
            None
        };
        // Output canvas stays at the working decimated resolution so Rive's
        // hardware bilinear sampler upsamples it cleanly during vector-clipped composite!
        let (final_w, final_h) = match schedule {
            Some(s) if s.decimation_k > 0 => (
                (out_w >> s.decimation_k).max(1),
                (out_h >> s.decimation_k).max(1),
            ),
            _ => (out_w, out_h),
        };
        ensure_retained_target(factory, &ore, &mut state.output, final_w, final_h)?;

        let Some(pipelines) = self.pipelines.as_ref() else {
            return Ok(None);
        };
        let Some(out_target) = state.output.as_ref() else {
            return Ok(None);
        };
        let out_view = out_target.view.clone();
        let out_canvas = out_target.canvas.clone();
        let target_format = ore.borrow().canvasTargetFormat();
        let src_view = {
            let mut ctx = ore.borrow_mut();
            wrap_canvas_for_sampling(&mut *ctx, scene_canvas)
                .ok_or_else(|| "backdrop_filter failed to wrap scene canvas".to_owned())?
        };

        let mut ubo_cursor = 0usize;
        if has_blur {
            let cm_opt = has_cm.then_some(spec.color_matrix);
            run_blur_chain(
                &ore,
                pipelines,
                state,
                &mut ubo_cursor,
                &src_view,
                out_w,
                out_h,
                spec.roi_uv,
                spec.blur_px,
                spec.min_decimation_k,
                cm_opt,
                target_format,
                Some(&out_view),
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
                &src_view,
                &out_view,
                &ubo_data,
            )?;
        }

        factory.scrub_state_after_ore();
        Ok(Some(out_canvas))
    }
}

/// Executes the iOS-style decimation pyramid + horizontal & vertical separable
/// Gaussian blur (with optional fused 5x4 color matrix on the vertical pass).
/// Writes into `dest_view` if provided, or into `state.ping_b` and returns its view.
#[allow(clippy::too_many_arguments)]
fn run_blur_chain(
    ore: &OreContextHandle,
    pipelines: &CompiledFilterPipelines,
    state: &mut FilterSurfaceState,
    ubo_cursor: &mut usize,
    src_view: &AnyResourceHandle,
    roi_w: u32,
    roi_h: u32,
    roi_uv: [f32; 4],
    blur_px: f32,
    min_decimation_k: u32,
    fused_cm: Option<ColorMatrix5x4>,
    format: TextureFormat,
    dest_view: Option<&AnyResourceHandle>,
) -> Result<AnyResourceHandle, String> {
    let schedule = plan_gaussian_schedule(blur_px, min_decimation_k);
    let k = schedule.decimation_k as usize;

    // 1. Power-of-2 tent/box decimation pyramid (crops ROI directly on pass 0).
    let mut cur_view = src_view.clone();
    let mut cur_w = roi_w.max(1);
    let mut cur_h = roi_h.max(1);
    let mut cur_uv_rect = roi_uv;

    if k > 0 {
        let mut target_dims = Vec::with_capacity(k);
        let mut w = cur_w;
        let mut h = cur_h;
        for _ in 0..k {
            w = (w / 2).max(1);
            h = (h / 2).max(1);
            target_dims.push((w, h));
        }
        {
            let mut ctx = ore.borrow_mut();
            ensure_downsample_chain(&mut *ctx, &mut state.downsample_chain, &target_dims, format)?;
        }
        for (level, &(dw, dh)) in target_dims.iter().enumerate() {
            let dst_view = state.downsample_chain[level].view.clone();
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
                &cur_view,
                &dst_view,
                &ubo_data,
            )?;
            cur_view = dst_view;
            cur_w = dw;
            cur_h = dh;
            cur_uv_rect = [0.0, 0.0, 1.0, 1.0];
        }
    }

    // 2. Horizontal separable Gaussian pass -> `state.ping_a` at `(cur_w, cur_h)`.
    {
        let mut ctx = ore.borrow_mut();
        ensure_scratch_tex(&mut *ctx, &mut state.ping_a, cur_w, cur_h, format)?;
    }
    let ping_a_view = state
        .ping_a
        .as_ref()
        .map(|t| t.view.clone())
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
        &cur_view,
        &ping_a_view,
        &h_ubo,
    )?;

    // 3. Vertical separable Gaussian pass (with optional fused 5x4 color matrix) -> final view.
    let final_view = if let Some(dst) = dest_view {
        dst.clone()
    } else {
        let mut ctx = ore.borrow_mut();
        ensure_scratch_tex(&mut *ctx, &mut state.ping_b, cur_w, cur_h, format)?;
        state
            .ping_b
            .as_ref()
            .map(|t| t.view.clone())
            .ok_or_else(|| "css_filter missing vertical blur scratch target".to_owned())?
    };

    let v_texel_u = 1.0 / cur_w.max(1) as f32;
    let v_texel_v = 1.0 / cur_h.max(1) as f32;
    let v_ubo = FilterUniformData {
        uv_rect: [0.0, 0.0, 1.0, 1.0],
        uv_bounds: [
            0.5 * v_texel_u,
            0.5 * v_texel_v,
            (1.0 - 0.5 * v_texel_u).max(0.5 * v_texel_u),
            (1.0 - 0.5 * v_texel_v).max(0.5 * v_texel_v),
        ],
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
    run_single_tex_pass(
        ore,
        &pipelines.gaussian,
        &pipelines.linear_clamp_sampler,
        state,
        ubo_cursor,
        &ping_a_view,
        &final_view,
        &v_ubo,
    )?;

    Ok(final_view)
}

#[allow(clippy::too_many_arguments)]
fn run_single_tex_pass(
    ore: &OreContextHandle,
    pass_pipe: &CompiledPassPipeline,
    sampler: &AnyResourceHandle,
    state: &mut FilterSurfaceState,
    ubo_cursor: &mut usize,
    src_view: &AnyResourceHandle,
    dst_view: &AnyResourceHandle,
    ubo_data: &FilterUniformData,
) -> Result<(), String> {
    let bytes = ubo_data.to_bytes();
    let bind_group = {
        let mut ctx = ore.borrow_mut();
        let ubo = next_ubo(&mut *ctx, state, ubo_cursor, &bytes)?;
        let ubo_entries = [UBOEntry {
            slot: 0,
            buffer: Some(&ubo),
            offset: 0,
            size: 0,
        }];
        let tex_entries = [TexEntry {
            slot: 1,
            view: Some(src_view),
        }];
        let samp_entries = [SampEntry {
            slot: 3,
            sampler: Some(sampler),
        }];
        ctx.clearLastError();
        ctx.makeBindGroup(&BindGroupDesc {
            layout: Some(&pass_pipe.layout),
            ubos: &ubo_entries,
            uboCount: ubo_entries.len() as u32,
            textures: &tex_entries,
            textureCount: tex_entries.len() as u32,
            samplers: &samp_entries,
            samplerCount: samp_entries.len() as u32,
            label: Some("nux.css_filter.bg1"),
        })
        .ok_or_else(|| format!("css_filter bind group failed: {}", ctx.lastError()))?
    };
    issue_fullscreen_triangle(ore, &pass_pipe.pipeline, &bind_group, dst_view)
}

#[allow(clippy::too_many_arguments)]
fn run_two_tex_pass(
    ore: &OreContextHandle,
    pass_pipe: &CompiledPassPipeline,
    sampler: &AnyResourceHandle,
    state: &mut FilterSurfaceState,
    ubo_cursor: &mut usize,
    src_view: &AnyResourceHandle,
    aux_view: &AnyResourceHandle,
    dst_view: &AnyResourceHandle,
    ubo_data: &FilterUniformData,
) -> Result<(), String> {
    let bytes = ubo_data.to_bytes();
    let bind_group = {
        let mut ctx = ore.borrow_mut();
        let ubo = next_ubo(&mut *ctx, state, ubo_cursor, &bytes)?;
        let ubo_entries = [UBOEntry {
            slot: 0,
            buffer: Some(&ubo),
            offset: 0,
            size: 0,
        }];
        let tex_entries = [
            TexEntry {
                slot: 1,
                view: Some(src_view),
            },
            TexEntry {
                slot: 2,
                view: Some(aux_view),
            },
        ];
        let samp_entries = [
            SampEntry {
                slot: 3,
                sampler: Some(sampler),
            },
            SampEntry {
                slot: 4,
                sampler: Some(sampler),
            },
        ];
        ctx.clearLastError();
        ctx.makeBindGroup(&BindGroupDesc {
            layout: Some(&pass_pipe.layout),
            ubos: &ubo_entries,
            uboCount: ubo_entries.len() as u32,
            textures: &tex_entries,
            textureCount: tex_entries.len() as u32,
            samplers: &samp_entries,
            samplerCount: samp_entries.len() as u32,
            label: Some("nux.css_filter.bg2"),
        })
        .ok_or_else(|| format!("css_filter 2-tex bind group failed: {}", ctx.lastError()))?
    };
    issue_fullscreen_triangle(ore, &pass_pipe.pipeline, &bind_group, dst_view)
}

fn issue_fullscreen_triangle(
    ore: &OreContextHandle,
    pipeline: &AnyResourceHandle,
    bind_group: &AnyResourceHandle,
    dst_view: &AnyResourceHandle,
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
) -> Result<AnyResourceHandle, String> {
    let idx = *cursor;
    *cursor = idx.saturating_add(1);
    while state.ubos.len() <= idx {
        ctx.clearLastError();
        let zero = [0u8; FILTER_UBO_BYTE_SIZE];
        let buf = ctx
            .makeBuffer(&BufferDesc {
                usage: BufferUsage::uniform,
                size: FILTER_UBO_BYTE_SIZE as u32,
                data: Some(&zero),
                immutable: false,
                label: Some("nux.css_filter.ubo"),
            })
            .ok_or_else(|| format!("css_filter UBO create failed: {}", ctx.lastError()))?;
        state.ubos.push(buf);
    }
    let buf = state.ubos[idx].clone();
    let _ = buf.update(bytes, FILTER_UBO_BYTE_SIZE as u32, 0);
    Ok(buf)
}

fn ensure_scratch_tex(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<ScratchTex>,
    width: u32,
    height: u32,
    format: TextureFormat,
) -> Result<(), String> {
    if slot
        .as_ref()
        .is_some_and(|s| s.width == width && s.height == height)
    {
        return Ok(());
    }
    *slot = Some(make_scratch_tex(ctx, width, height, format)?);
    Ok(())
}

fn ensure_downsample_chain(
    ctx: &mut dyn ContextApi,
    chain: &mut Vec<ScratchTex>,
    dims: &[(u32, u32)],
    format: TextureFormat,
) -> Result<(), String> {
    if chain.len() == dims.len()
        && chain
            .iter()
            .zip(dims.iter())
            .all(|(s, &(w, h))| s.width == w && s.height == h)
    {
        return Ok(());
    }
    chain.clear();
    for &(w, h) in dims {
        chain.push(make_scratch_tex(ctx, w, h, format)?);
    }
    Ok(())
}

fn make_scratch_tex(
    ctx: &mut dyn ContextApi,
    width: u32,
    height: u32,
    format: TextureFormat,
) -> Result<ScratchTex, String> {
    ctx.clearLastError();
    let tex = ctx
        .makeTexture(&TextureDesc {
            width: width.max(1),
            height: height.max(1),
            depthOrArrayLayers: 1,
            format,
            renderTarget: true,
            numMipmaps: 1,
            sampleCount: 1,
            label: Some("nux.css_filter.scratch"),
            ..TextureDesc::default()
        })
        .ok_or_else(|| format!("css_filter scratch texture failed: {}", ctx.lastError()))?;
    ctx.clearLastError();
    let view = ctx
        .makeTextureView(&TextureViewDesc {
            texture: Some(&tex),
            dimension: TextureViewDimension::texture2D,
            aspect: TextureAspect::all,
            baseMipLevel: 0,
            mipCount: 1,
            baseLayer: 0,
            layerCount: 1,
        })
        .ok_or_else(|| format!("css_filter scratch view failed: {}", ctx.lastError()))?;
    Ok(ScratchTex {
        _texture: tex,
        view,
        width: width.max(1),
        height: height.max(1),
    })
}

fn wrap_canvas_for_sampling(
    ctx: &mut dyn ContextApi,
    canvas: &RenderCanvasHandle,
) -> Option<AnyResourceHandle> {
    let info = canvas_texture_info(canvas);
    if ctx.isRecording() {
        ctx.recordWrapCanvasImage(info)
    } else {
        unsafe { ctx.wrapCanvasSampleView(info) }
    }
}

fn estimate_element_filter_bytes(src_w: u32, src_h: u32, spec: &CssFilterSpec) -> u64 {
    let base = u64::from(src_w) * u64::from(src_h) * 4;
    // Output target + source capture already held by the caller.
    let mut total = base.saturating_mul(2);
    let has_blur = spec.blur_px.is_finite() && spec.blur_px > 0.01;
    let shadow = spec.drop_shadow.filter(|s| s.is_active());
    if shadow.is_some() && has_blur {
        // Dedicated `shadow_tmp` intermediate.
        total = total.saturating_add(base);
    }
    let mut blur_peak = 0u64;
    for r in [
        has_blur.then_some(spec.blur_px),
        shadow
            .filter(|s| s.blur_px.is_finite() && s.blur_px > 0.01)
            .map(|s| s.blur_px),
    ]
    .into_iter()
    .flatten()
    {
        let sched = plan_gaussian_schedule(r, spec.min_decimation_k);
        let mut chain_bytes = 0u64;
        let (mut mw, mut mh) = (src_w, src_h);
        for _ in 0..sched.decimation_k {
            mw = mw.div_ceil(2).max(1);
            mh = mh.div_ceil(2).max(1);
            chain_bytes = chain_bytes.saturating_add(u64::from(mw) * u64::from(mh) * 4);
        }
        // `ping_a` + optional `ping_b` at working resolution.
        let work = u64::from(mw) * u64::from(mh) * 4;
        chain_bytes = chain_bytes.saturating_add(work.saturating_mul(2));
        blur_peak = blur_peak.max(chain_bytes);
    }
    total.saturating_add(blur_peak)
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
}
