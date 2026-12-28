//! WGSL hook prelude, deterministic procedural helpers (`nux_procedurals`),
//! auto-vertex injection, and `Inputs` metadata parsing for Primer's
//! declarative shader hooks (`shader`, `shader-effect`, `shader-paint`).
//!
//! Authors write small, focused WGSL modules declaring an optional
//! `struct Inputs { ... }` and a hook entry point (`fs_main`, `vs_main` +
//! `fs_main`, or `paint(c: NuxPaint) -> vec4<f32>`). This module wraps the
//! authored WGSL with the canonical Group 0 (`nux: NuxFrame`, `nux_layer` /
//! `nux_prev` / `nux_sampler`) and Group 1 (`input: Inputs`) bindings before
//! `naga` validates, reflects, and compiles it to WebGPU, WebGL2, Metal, and
//! Vulkan.

use std::collections::{BTreeMap, BTreeSet};

use crate::shader::ShaderAssemblyError;
use crate::shader::nxif::{
    MAX_NXIF_PASS_READS, NUX_PASS_INPUT_LAYER, NUX_PASS_INPUT_PREV, NUX_PASS_PREV_SUFFIX,
    ShaderPassSpec, parse_pass_prev_read, pass_reads_upstream_pass, validate_multipass_dag,
};

/// Which Primer shader hook contract a WGSL module targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShaderHookKind {
    /// Standalone `<shader>` box (fullscreen quad, grid, instanced, or custom vertex mesh).
    Surface = 0,
    /// Element `<shader-effect>` capturing a live UI subtree into `nux_layer`.
    LayerEffect = 1,
    /// 2D vector fill/stroke/text `<shader-paint>` implementing `fn paint(c: NuxPaint) -> vec4<f32>`.
    Paint = 2,
    /// 3D `<scene3d>` material hook implementing `fn fs_material(in: NuxFrag3d) -> NuxMaterialOut`
    /// and optional `fn vs_material(v: NuxVert3d) -> NuxVert3d`.
    Material3d = 3,
}

impl ShaderHookKind {
    pub fn from_wire(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Surface),
            1 => Some(Self::LayerEffect),
            2 => Some(Self::Paint),
            3 => Some(Self::Material3d),
            _ => None,
        }
    }
}

/// Geometry input contract for a shader hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShaderGeometryKind {
    /// Engine draws a fullscreen triangle (3 vertices, no vertex buffer needed).
    Quad = 0,
    /// Engine draws a subdivided `(cols, rows)` vertex grid with `@location(0) pos: vec2<f32>` and `@location(1) uv: vec2<f32>`.
    Grid = 1,
    /// Author provides `@vertex fn vs_main(...)` using `@builtin(vertex_index)` / `@builtin(instance_index)`.
    Custom = 2,
}

impl ShaderGeometryKind {
    pub fn from_wire(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Quad),
            1 => Some(Self::Grid),
            2 => Some(Self::Custom),
            _ => None,
        }
    }
}

/// Parsed authoring metadata attached to a field of `struct Inputs` via `///` doc comments.
///
/// Supported directives on `///` lines immediately preceding a field:
/// - `color` — marks a `vec4<f32>` field as an sRGB color uniform.
/// - `default=<value>` — scalar (`0.6`), boolean (`true`/`false`), hex color (`#2288cc` / `#2288ccff`),
///   or comma-separated components (`0.2,0.5,0.8,1.0`).
/// - `range=<min>..<max>` — inclusive numeric bounds for compile-time validation & Studio sliders.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InputFieldAnnotation {
    pub is_color: bool,
    pub is_bool: bool,
    pub default: Option<[f32; 4]>,
    pub range: Option<(f32, f32)>,
}

/// Parsed options from `/// @hook material3d [alpha=opaque|mask|blend|add] [double_sided] [unlit]`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ParsedMaterial3dDirective {
    pub saw_directive: bool,
    pub alpha_mode: u8,
    pub double_sided: bool,
    pub unlit: bool,
}

/// Assembled WGSL ready for `naga` parsing/validation, along with parsed field annotations.
#[derive(Debug, Clone)]
pub(crate) struct PreparedHookWgsl {
    pub wgsl: String,
    pub has_inputs_struct: bool,
    pub annotations: BTreeMap<String, InputFieldAnnotation>,
    pub passes: Vec<ShaderPassSpec>,
    pub material_directive: ParsedMaterial3dDirective,
    /// Byte range in `wgsl` corresponding to the leading authored global directives (`enable`/`requires`/`diagnostic`).
    pub directive_range_in_expanded: std::ops::Range<usize>,
    /// Byte range in `wgsl` corresponding to the authored body (starting at `authored_body_offset` in original source).
    pub authored_body_in_expanded: std::ops::Range<usize>,
    /// Starting byte offset of the authored body in the original authored source string.
    pub authored_body_offset: usize,
    /// True when `nux_layer` sample coordinates in `authored_body` were rewritten
    /// through `_nux_layer_uv` for 64px-bucketed offscreen capture sub-rect sampling.
    pub rewrote_layer_subrect: bool,
}

const GROUP0_FRAME_STRUCT_PRELUDE: &str = r#"// --- Nuxie Engine Group 0 Frame Prelude ---
struct NuxFrame {
    time: f32,
    dt: f32,
    width: f32,
    height: f32,
    pixel_ratio: f32,
    pointer_x: f32,
    pointer_y: f32,
    pointer_down: f32,
};

struct NuxVert {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};
"#;

const GROUP0_FRAME_STRUCT_LAYER_SUBRECT_PRELUDE: &str = r#"// --- Nuxie Engine Group 0 Frame Prelude ---
struct NuxFrame {
    time: f32,
    dt: f32,
    width: f32,
    height: f32,
    pixel_ratio: f32,
    pointer_x: f32,
    pointer_y: f32,
    pointer_down: f32,
    _nux_scroll: vec2<f32>,
    _nux_pad0: vec2<f32>,
    _nux_safe_area: vec4<f32>,
    _nux_layer_uv_scale_min: vec4<f32>,
    _nux_layer_uv_max: vec4<f32>,
};

struct NuxVert {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};
"#;

const GROUP0_LAYER_SUBRECT_HELPERS: &str = r#"fn _nux_layer_uv(uv: vec2<f32>) -> vec2<f32> {
    let _nux_s = nux._nux_layer_uv_scale_min.xy;
    let _nux_lo = nux._nux_layer_uv_scale_min.zw;
    let _nux_hi = nux._nux_layer_uv_max.xy;
    return select(uv, clamp(uv * _nux_s, _nux_lo, _nux_hi), all(_nux_s > vec2<f32>(0.0)));
}
fn _nux_layer_grad(d: vec2<f32>) -> vec2<f32> {
    let _nux_s = nux._nux_layer_uv_scale_min.xy;
    return select(d, d * _nux_s, all(_nux_s > vec2<f32>(0.0)));
}
"#;

const GROUP0_FRAME_BINDING: &str = "@group(0) @binding(0) var<uniform> nux: NuxFrame;\n";

const GROUP0_LAYER_BINDINGS: &str = r#"@group(0) @binding(1) var nux_layer: texture_2d<f32>;
@group(0) @binding(2) var nux_sampler: sampler;
"#;

const GROUP0_PREV_BINDINGS: &str = r#"@group(0) @binding(1) var nux_prev: texture_2d<f32>;
@group(0) @binding(2) var nux_sampler: sampler;
"#;

const NUX_PROC_HEADER: &str = "// --- Nuxie Deterministic Procedural Prelude (nux_procedurals) ---\n";
const NUX_PROC_PI: &str = "const NUX_PI: f32 = 3.141592653589793;\n";
const NUX_PROC_TAU: &str = "const NUX_TAU: f32 = 6.283185307179586;\n";

const NUX_PROC_ROTL: &str = r#"fn nux_rotl(x: u32, k: u32) -> u32 {
    return (x << k) | (x >> (32u - k));
}
"#;

const NUX_PROC_HASH: &str = r#"// Bob Jenkins lookup3 finalizer — deterministic integer hash across Metal/Vulkan/WebGPU/WebGL2.
fn nux_hash(x: u32, y: u32, z: u32) -> u32 {
    var a: u32 = 0xdeadbeefu + 13u + x;
    var b: u32 = 0xdeadbeefu + 13u + y;
    var c: u32 = 0xdeadbeefu + 13u + z;
    c = c ^ b; c = c - nux_rotl(b, 14u);
    a = a ^ c; a = a - nux_rotl(c, 11u);
    b = b ^ a; b = b - nux_rotl(a, 25u);
    c = c ^ b; c = c - nux_rotl(b, 16u);
    a = a ^ c; a = a - nux_rotl(c, 4u);
    b = b ^ a; b = b - nux_rotl(a, 14u);
    c = c ^ b; c = c - nux_rotl(b, 24u);
    return c;
}
"#;

const NUX_PROC_RANDOM: &str = r#"fn nux_random(p: vec3<i32>) -> f32 {
    return f32(nux_hash(u32(p.x), u32(p.y), u32(p.z))) / 4294967295.0;
}
"#;

const NUX_PROC_RANDOM3: &str = r#"fn nux_random3(p: vec3<i32>) -> vec3<f32> {
    return vec3<f32>(
        nux_random(p),
        nux_random(p.yzx + vec3<i32>(19, 47, 101)),
        nux_random(p.zxy + vec3<i32>(73, 11, 29))
    );
}
"#;

const NUX_PROC_GRAD3: &str = r#"fn nux_grad3(h_in: u32, p: vec3<f32>) -> f32 {
    let h = h_in & 15u;
    let u = select(p.y, p.x, h < 8u);
    let v = select(select(p.z, p.x, h == 12u || h == 14u), p.y, h < 4u);
    let su = select(u, -u, (h & 1u) != 0u);
    let sv = select(v, -v, (h & 2u) != 0u);
    return su + sv;
}
"#;

const NUX_PROC_NOISE3D: &str = r#"// Quintic-interpolated 3D Perlin noise in roughly [-1, 1].
fn nux_noise3d(p: vec3<f32>) -> f32 {
    let cell = vec3<i32>(floor(p));
    let f = fract(p);
    let t = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let x0 = u32(cell.x);
    let x1 = u32(cell.x + 1);
    let y0 = u32(cell.y);
    let y1 = u32(cell.y + 1);
    let z0 = u32(cell.z);
    let z1 = u32(cell.z + 1);
    let c00 = mix(
        nux_grad3(nux_hash(x0, y0, z0), f),
        nux_grad3(nux_hash(x1, y0, z0), f - vec3<f32>(1.0, 0.0, 0.0)),
        t.x
    );
    let c10 = mix(
        nux_grad3(nux_hash(x0, y1, z0), f - vec3<f32>(0.0, 1.0, 0.0)),
        nux_grad3(nux_hash(x1, y1, z0), f - vec3<f32>(1.0, 1.0, 0.0)),
        t.x
    );
    let c0 = mix(c00, c10, t.y);
    let c01 = mix(
        nux_grad3(nux_hash(x0, y0, z1), f - vec3<f32>(0.0, 0.0, 1.0)),
        nux_grad3(nux_hash(x1, y0, z1), f - vec3<f32>(1.0, 0.0, 1.0)),
        t.x
    );
    let c11 = mix(
        nux_grad3(nux_hash(x0, y1, z1), f - vec3<f32>(0.0, 1.0, 1.0)),
        nux_grad3(nux_hash(x1, y1, z1), f - vec3<f32>(1.0, 1.0, 1.0)),
        t.x
    );
    let c1 = mix(c01, c11, t.y);
    return 0.982 * mix(c0, c1, t.z);
}
"#;

const NUX_PROC_GRAD2: &str = r#"fn nux_grad2(h_in: u32, px: f32, py: f32) -> f32 {
    let h = h_in & 15u;
    let u = select(py, px, h < 8u);
    let v = select(select(0.0, px, h == 12u || h == 14u), py, h < 4u);
    let su = select(u, -u, (h & 1u) != 0u);
    let sv = select(v, -v, (h & 2u) != 0u);
    return su + sv;
}
"#;

const NUX_PROC_NOISE2D: &str = r#"fn nux_noise2d(p: vec2<f32>) -> f32 {
    let cell = vec2<i32>(floor(p));
    let f = fract(p);
    let t = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let x0 = u32(cell.x);
    let x1 = u32(cell.x + 1);
    let y0 = u32(cell.y);
    let y1 = u32(cell.y + 1);
    let c00 = mix(
        nux_grad2(nux_hash(x0, y0, 0u), f.x, f.y),
        nux_grad2(nux_hash(x1, y0, 0u), f.x - 1.0, f.y),
        t.x
    );
    let c10 = mix(
        nux_grad2(nux_hash(x0, y1, 0u), f.x, f.y - 1.0),
        nux_grad2(nux_hash(x1, y1, 0u), f.x - 1.0, f.y - 1.0),
        t.x
    );
    return 0.982 * mix(c00, c10, t.y);
}
"#;

const NUX_PROC_FBM2D: &str = r#"fn nux_fbm2d(p_in: vec2<f32>) -> f32 {
    let p0 = p_in;
    let p1 = p0 * 2.02 + vec2<f32>(17.3, 31.7);
    let p2 = p1 * 2.02 + vec2<f32>(17.3, 31.7);
    let p3 = p2 * 2.02 + vec2<f32>(17.3, 31.7);
    return (((0.5 * nux_noise2d(p0)) + 0.25 * nux_noise2d(p1))
        + 0.125 * nux_noise2d(p2))
        + 0.0625 * nux_noise2d(p3);
}
"#;

const NUX_PROC_VORONOI2D: &str = r#"// 2D Voronoi returning vec2(nearest_dist, cell_hash_0_to_1).
fn nux_voronoi2d(p: vec2<f32>) -> vec2<f32> {
    let base = vec2<i32>(floor(p));
    let f = fract(p);
    var best_d: f32 = 8.0;
    var best_id: f32 = 0.0;
    for (var dy: i32 = -1; dy <= 1; dy = dy + 1) {
        for (var dx: i32 = -1; dx <= 1; dx = dx + 1) {
            let cell = base + vec2<i32>(dx, dy);
            let rnd = nux_random3(vec3<i32>(cell.x, cell.y, 0));
            let diff = vec2<f32>(f32(dx), f32(dy)) + rnd.xy - f;
            let d = dot(diff, diff);
            if d < best_d {
                best_d = d;
                best_id = rnd.z;
            }
        }
    }
    return vec2<f32>(sqrt(best_d), best_id);
}
"#;

const NUX_PROC_SRGB_CH_TO_LIN: &str = r#"fn nux_srgb_channel_to_linear(c: f32) -> f32 {
    let x = max(c, 0.0);
    return select(pow((x + 0.055) / 1.055, 2.4), x / 12.92, x <= 0.04045);
}
"#;

const NUX_PROC_SRGB_TO_LIN: &str = r#"fn nux_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        nux_srgb_channel_to_linear(c.r),
        nux_srgb_channel_to_linear(c.g),
        nux_srgb_channel_to_linear(c.b)
    );
}
"#;

const NUX_PROC_LIN_CH_TO_SRGB: &str = r#"fn nux_linear_channel_to_srgb(c: f32) -> f32 {
    let x = max(c, 0.0);
    return select(1.055 * pow(x, 1.0 / 2.4) - 0.055, x * 12.92, x <= 0.0031308);
}
"#;

const NUX_PROC_LIN_TO_SRGB: &str = r#"fn nux_linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        nux_linear_channel_to_srgb(c.r),
        nux_linear_channel_to_srgb(c.g),
        nux_linear_channel_to_srgb(c.b)
    );
}
"#;

/// Emits only the `nux_procedurals` constants and helper functions transitively
/// referenced by comment-stripped `code`, avoiding dead WGSL/MSL helper bloat
/// (~130 lines / ~9.7 KB MSL) on shaders that never invoke procedural helpers.
fn append_used_procedurals_prelude(out: &mut String, code: &str) {
    let need_pi = contains_ident(code, "NUX_PI");
    let need_tau = contains_ident(code, "NUX_TAU");
    let need_voronoi2d = contains_ident(code, "nux_voronoi2d");
    let need_fbm2d = contains_ident(code, "nux_fbm2d");
    let need_noise2d = need_fbm2d || contains_ident(code, "nux_noise2d");
    let need_grad2 = need_noise2d || contains_ident(code, "nux_grad2");
    let need_noise3d = contains_ident(code, "nux_noise3d");
    let need_grad3 = need_noise3d || contains_ident(code, "nux_grad3");
    let need_random3 = need_voronoi2d || contains_ident(code, "nux_random3");
    let need_random = need_random3 || contains_ident(code, "nux_random");
    let need_hash = need_random || need_noise2d || need_noise3d || contains_ident(code, "nux_hash");
    let need_rotl = need_hash || contains_ident(code, "nux_rotl");
    let need_srgb_to_lin = contains_ident(code, "nux_srgb_to_linear");
    let need_srgb_ch_to_lin =
        need_srgb_to_lin || contains_ident(code, "nux_srgb_channel_to_linear");
    let need_lin_to_srgb = contains_ident(code, "nux_linear_to_srgb");
    let need_lin_ch_to_srgb =
        need_lin_to_srgb || contains_ident(code, "nux_linear_channel_to_srgb");

    let any = need_pi
        || need_tau
        || need_rotl
        || need_grad3
        || need_grad2
        || need_srgb_ch_to_lin
        || need_lin_ch_to_srgb;
    if !any {
        return;
    }

    out.push_str(NUX_PROC_HEADER);
    if need_pi {
        out.push_str(NUX_PROC_PI);
    }
    if need_tau {
        out.push_str(NUX_PROC_TAU);
    }
    if need_rotl {
        out.push_str(NUX_PROC_ROTL);
    }
    if need_hash {
        out.push_str(NUX_PROC_HASH);
    }
    if need_random {
        out.push_str(NUX_PROC_RANDOM);
    }
    if need_random3 {
        out.push_str(NUX_PROC_RANDOM3);
    }
    if need_grad3 {
        out.push_str(NUX_PROC_GRAD3);
    }
    if need_noise3d {
        out.push_str(NUX_PROC_NOISE3D);
    }
    if need_grad2 {
        out.push_str(NUX_PROC_GRAD2);
    }
    if need_noise2d {
        out.push_str(NUX_PROC_NOISE2D);
    }
    if need_fbm2d {
        out.push_str(NUX_PROC_FBM2D);
    }
    if need_voronoi2d {
        out.push_str(NUX_PROC_VORONOI2D);
    }
    if need_srgb_ch_to_lin {
        out.push_str(NUX_PROC_SRGB_CH_TO_LIN);
    }
    if need_srgb_to_lin {
        out.push_str(NUX_PROC_SRGB_TO_LIN);
    }
    if need_lin_ch_to_srgb {
        out.push_str(NUX_PROC_LIN_CH_TO_SRGB);
    }
    if need_lin_to_srgb {
        out.push_str(NUX_PROC_LIN_TO_SRGB);
    }
}

const QUAD_AUTO_VERTEX: &str = r#"@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> NuxVert {
    let x = f32(i32(idx & 1u) * 4 - 1);
    let y = f32(i32((idx >> 1u) & 1u) * 4 - 1);
    var out: NuxVert;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    // Top-left UV origin (0,0) -> (1,1) matching CSS/Nuxie layout space.
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}
"#;

const QUAD_PASS_AUTO_VERTEX: &str = r#"@vertex
fn vs_quad(@builtin(vertex_index) idx: u32) -> NuxVert {
    let x = f32(i32(idx & 1u) * 4 - 1);
    let y = f32(i32((idx >> 1u) & 1u) * 4 - 1);
    var out: NuxVert;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}
"#;

const GRID_AUTO_VERTEX: &str = r#"@vertex
fn vs_main(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>) -> NuxVert {
    var out: NuxVert;
    out.pos = vec4<f32>(pos, 0.0, 1.0);
    out.uv = uv;
    return out;
}
"#;

const PAINT_PRELUDE: &str = r#"// --- Nuxie 2D Paint Context (shader-paint) ---
struct NuxPaint {
    position: vec2<f32>,
    uv: vec2<f32>,
    stroke_uv: vec2<f32>,
    time: f32,
    glyph_box: vec4<f32>,
    glyph_uv: vec2<f32>,
    glyph_index: u32,
    glyph_count: u32,
    line_index: u32,
    index_in_line: u32,
    run_index: u32,
};

struct NuxPaintMeta {
    glyph_box: vec4<f32>,
    glyph_index: u32,
    glyph_count: u32,
    line_index: u32,
    index_in_line: u32,
    run_index: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(3) var<uniform> nux_paint_meta: NuxPaintMeta;

struct NuxPaintVert {
    @builtin(position) pos: vec4<f32>,
    @location(0) local_pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) stroke_uv: vec2<f32>,
    @location(3) glyph_uv: vec2<f32>,
};

@vertex
fn vs_main(
    @location(0) clip_pos: vec2<f32>,
    @location(1) local_pos: vec2<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) stroke_uv: vec2<f32>,
    @location(4) glyph_uv: vec2<f32>,
) -> NuxPaintVert {
    var out: NuxPaintVert;
    out.pos = vec4<f32>(clip_pos, 0.0, 1.0);
    out.local_pos = local_pos;
    out.uv = uv;
    out.stroke_uv = stroke_uv;
    out.glyph_uv = glyph_uv;
    return out;
}
"#;

const PAINT_FRAGMENT_WRAPPER: &str = r#"@fragment
fn fs_main(in: NuxPaintVert) -> @location(0) vec4<f32> {
    let ctx = NuxPaint(
        in.local_pos,
        in.uv,
        in.stroke_uv,
        nux.time,
        nux_paint_meta.glyph_box,
        in.glyph_uv,
        nux_paint_meta.glyph_index,
        nux_paint_meta.glyph_count,
        nux_paint_meta.line_index,
        nux_paint_meta.index_in_line,
        nux_paint_meta.run_index,
    );
    return paint(ctx);
}
"#;

const MATERIAL3D_CORE_STRUCTS_PRELUDE: &str = r#"// --- Nuxie Engine Material3D Group 0 Prelude (720B NuxScene3d UBO, bindings 0..=12) ---
struct NuxLight3d {
    pos_type: vec4<f32>,
    dir_range: vec4<f32>,
    color_int: vec4<f32>,
    spot_params: vec4<f32>,
};

struct NuxScene3d {
    view_proj: mat4x4<f32>,
    model: mat4x4<f32>,
    shadow_view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    time: f32,
    dt: f32,
    width: f32,
    height: f32,
    base_color: vec4<f32>,
    emissive_mr: vec4<f32>,
    surface: vec4<f32>,
    key_color: vec4<f32>,
    fill_color: vec4<f32>,
    rim_color: vec4<f32>,
    base_uv_xform: vec4<f32>,
    mr_uv_xform: vec4<f32>,
    emissive_uv_xform: vec4<f32>,
    normal_uv_xform: vec4<f32>,
    occlusion_uv_xform: vec4<f32>,
    uv_rotations: vec4<f32>,
    pbr_extra: vec4<f32>,
    uv_sets: vec4<f32>,
    shadow_params: vec4<f32>,
    lights: array<NuxLight3d, 4>,
};

@group(0) @binding(0) var<uniform> nux: NuxScene3d;

struct NuxDeform3d {
    deform_info: vec4<u32>,
    active_morphs: array<vec4<f32>, 64>,
    joints: array<vec4<f32>, 384>,
};

@group(0) @binding(13) var<uniform> nux_deform: NuxDeform3d;
@group(0) @binding(14) var nux_morph_tex: texture_2d<f32>;
"#;

const MATERIAL3D_IO_AND_VERTEX_PRELUDE: &str = r#"struct NuxVertexIn3d {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) uv1: vec2<f32>,
};

struct NuxInstanceIn3d {
    @location(5) inst_row0: vec4<f32>,
    @location(6) inst_row1: vec4<f32>,
    @location(7) inst_row2: vec4<f32>,
    @location(8) inst_color: vec4<f32>,
    @location(9) inst_custom: vec4<f32>,
};

struct NuxSkinIn3d {
    @location(5) joints: vec4<u32>,
    @location(6) weights: vec4<f32>,
};

struct NuxVertexOut3d {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) uv1: vec2<f32>,
    @location(5) instance_color: vec4<f32>,
    @location(6) instance_custom: vec4<f32>,
};

struct NuxVert3d {
    position: vec3<f32>,
    normal: vec3<f32>,
    uv: vec2<f32>,
    color: vec4<f32>,
    uv1: vec2<f32>,
    instance_color: vec4<f32>,
    instance_custom: vec4<f32>,
};

struct NuxFrag3d {
    world_pos: vec3<f32>,
    world_normal: vec3<f32>,
    uv: vec2<f32>,
    uv1: vec2<f32>,
    color: vec4<f32>,
    instance_color: vec4<f32>,
    instance_custom: vec4<f32>,
    time: f32,
    front_facing: bool,
};

struct NuxMaterialOut {
    albedo: vec3<f32>,
    alpha: f32,
    metallic: f32,
    roughness: f32,
    emissive: vec3<f32>,
    normal: vec3<f32>,
    ao: f32,
    unlit: f32,
};

fn _nux_reconstruct_instance_model(
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
) -> mat4x4<f32> {
    return mat4x4<f32>(
        vec4<f32>(row0.x, row1.x, row2.x, 0.0),
        vec4<f32>(row0.y, row1.y, row2.y, 0.0),
        vec4<f32>(row0.z, row1.z, row2.z, 0.0),
        vec4<f32>(row0.w, row1.w, row2.w, 1.0),
    );
}

fn _nux_transform_normal(model: mat4x4<f32>, local_normal: vec3<f32>) -> vec3<f32> {
    let raw_c0 = model[0].xyz;
    let raw_c1 = model[1].xyz;
    let raw_c2 = model[2].xyz;
    let basis_scale = max(max(length(raw_c0), length(raw_c1)), length(raw_c2));
    let inv_scale = select(1.0, 1.0 / basis_scale, basis_scale > 1e-20);
    let c0 = raw_c0 * inv_scale;
    let c1 = raw_c1 * inv_scale;
    let c2 = raw_c2 * inv_scale;
    let n0 = cross(c1, c2);
    let n1 = cross(c2, c0);
    let n2 = cross(c0, c1);
    let det = dot(c0, n0);
    let sign_det = select(-1.0, 1.0, det >= 0.0);
    let wn = (n0 * local_normal.x + n1 * local_normal.y + n2 * local_normal.z) * sign_det;
    let wn_len = length(wn);
    return select(vec3<f32>(0.0, 1.0, 0.0), wn / wn_len, wn_len > 1e-6);
}

fn _nux_fetch_morph_delta(texel_idx: u32) -> vec3<f32> {
    let x = i32(texel_idx & nux_deform.deform_info.z);
    let y = i32(texel_idx >> nux_deform.deform_info.w);
    return textureLoad(nux_morph_tex, vec2<i32>(x, y), 0).xyz;
}
"#;

const MATERIAL3D_PBR_DEFAULT_PRELUDE: &str = r#"var<private> _nux_base_sample: vec4<f32>;
var<private> _nux_mr_sample: vec4<f32>;
var<private> _nux_em_sample: vec4<f32>;
var<private> _nux_normal_sample: vec4<f32>;
var<private> _nux_occ_sample: vec4<f32>;
var<private> _nux_dp1: vec3<f32>;
var<private> _nux_dp2: vec3<f32>;
var<private> _nux_duv1: vec2<f32>;
var<private> _nux_duv2: vec2<f32>;

fn _nux_select_uv(uv0: vec2<f32>, uv1: vec2<f32>, set_idx: f32) -> vec2<f32> {
    return select(uv0, uv1, set_idx > 0.5);
}

fn _nux_transform_uv(uv: vec2<f32>, xform: vec4<f32>, rot: f32) -> vec2<f32> {
    let s = uv * xform.zw;
    let c = cos(rot);
    let sn = sin(rot);
    let r = vec2<f32>(s.x * c - s.y * sn, s.x * sn + s.y * c);
    return r + xform.xy;
}

fn _nux_pbr_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2));
}

fn _nux_perturb_normal(
    n: vec3<f32>,
    dp1: vec3<f32>,
    dp2: vec3<f32>,
    duv1: vec2<f32>,
    duv2: vec2<f32>,
    tex_sample: vec3<f32>,
    scale: f32,
) -> vec3<f32> {
    if abs(scale) < 1e-6 {
        return n;
    }
    let det = duv1.x * duv2.y - duv2.x * duv1.y;
    if abs(det) <= 1e-20 {
        return n;
    }
    let s = select(-1.0, 1.0, det > 0.0);
    let t_raw = (dp1 * duv2.y - dp2 * duv1.y) * s;
    let b_raw = (dp2 * duv1.x - dp1 * duv2.x) * s;
    let t_ortho = t_raw - n * dot(n, t_raw);
    let b_ortho = b_raw - n * dot(n, b_raw);
    let t_len = length(t_ortho);
    let b_len = length(b_ortho);
    if t_len <= 1e-12 || b_len <= 1e-12 {
        return n;
    }
    let t = t_ortho / t_len;
    let b = b_ortho / b_len;
    let map_n_raw = vec3<f32>(
        (tex_sample.xy * 2.0 - vec2<f32>(1.0)) * scale,
        tex_sample.z * 2.0 - 1.0,
    );
    let map_len = length(map_n_raw);
    if map_len <= 1e-6 {
        return n;
    }
    let map_n = map_n_raw / map_len;
    let perturbed = t * map_n.x + b * map_n.y + n * map_n.z;
    let plen = length(perturbed);
    return select(n, perturbed / plen, plen > 1e-6);
}

fn nux_pbr_default(frag: NuxFrag3d) -> NuxMaterialOut {
    let base = vec4<f32>(_nux_pbr_srgb_to_linear(_nux_base_sample.rgb), _nux_base_sample.a)
        * nux.base_color * frag.color * frag.instance_color;
    var n = normalize(frag.world_normal);
    n = _nux_perturb_normal(n, _nux_dp1, _nux_dp2, _nux_duv1, _nux_duv2, _nux_normal_sample.rgb, nux.pbr_extra.y);
    if !frag.front_facing {
        n = -n;
    }
    let metallic = clamp(nux.emissive_mr.w * _nux_mr_sample.b, 0.0, 1.0);
    let roughness = clamp(nux.surface.x * _nux_mr_sample.g, 0.06, 1.0);
    let ao = mix(1.0, _nux_occ_sample.r, clamp(nux.pbr_extra.z, 0.0, 1.0));
    let emissive = _nux_pbr_srgb_to_linear(_nux_em_sample.rgb) * nux.emissive_mr.xyz;
    return NuxMaterialOut(base.rgb, base.a, metallic, roughness, emissive, n, ao, 0.0);
}
"#;

const MATERIAL3D_TONEMAP_AND_UNLIT_PRELUDE: &str = r#"fn _nux_tonemap_aces(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn _nux_tonemap_agx(color: vec3<f32>) -> vec3<f32> {
    // Blender AgX minimal log2 + 6th-order polynomial contrast approximation
    // (returns linear display-referred RGB for the shared 1/2.2 sRGB output stage).
    let min_ev = -12.47393;
    let max_ev = 4.026069;
    let agx_mat = mat3x3<f32>(
        vec3<f32>(0.842479062253094, 0.0423282422610123, 0.0423756549057051),
        vec3<f32>(0.0784335999999992, 0.878468636469772, 0.0784336),
        vec3<f32>(0.0792237451477643, 0.0791661274605434, 0.879142973793104),
    );
    let agx_mat_inv = mat3x3<f32>(
        vec3<f32>(1.19687900512017, -0.0528968517574562, -0.0529716355144438),
        vec3<f32>(-0.0980208811401368, 1.15190312990417, -0.0980434501171241),
        vec3<f32>(-0.0990297440797205, -0.0989611768448433, 1.15107367264116),
    );
    var v = agx_mat * max(color, vec3<f32>(0.0));
    v = clamp(log2(max(v, vec3<f32>(1e-10))), vec3<f32>(min_ev), vec3<f32>(max_ev));
    let x = (v - vec3<f32>(min_ev)) / (max_ev - min_ev);
    let x2 = x * x;
    let x4 = x2 * x2;
    let poly = 15.5 * x4 * x2
        - 40.14 * x4 * x
        + 31.96 * x4
        - 6.868 * x2 * x
        + 0.4298 * x2
        + 0.1191 * x
        - vec3<f32>(0.00232);
    let srgb_out = clamp(agx_mat_inv * poly, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(
        vec3<f32>(0.0),
        pow(max(srgb_out, vec3<f32>(1e-6)), vec3<f32>(2.2)),
        srgb_out > vec3<f32>(0.0),
    );
}

fn nux_unlit(rgb: vec3<f32>, alpha: f32) -> NuxMaterialOut {
    return NuxMaterialOut(
        rgb,
        alpha,
        0.0,
        1.0,
        vec3<f32>(0.0, 0.0, 0.0),
        vec3<f32>(0.0, 1.0, 0.0),
        1.0,
        1.0,
    );
}
"#;

const MATERIAL3D_SHADE_UNLIT_PRELUDE: &str = r#"fn _nux_shade_material_unlit(mat: NuxMaterialOut) -> vec4<f32> {
    let alpha_mode = nux.surface.w;
    let cutoff = nux.surface.y;
    if alpha_mode > 0.5 && alpha_mode < 1.5 && mat.alpha < cutoff {
        discard;
    }

    let color = mat.albedo + mat.emissive;
    let exposed = color * nux.camera_pos.w;
    let tm = nux.surface.z;
    var mapped: vec3<f32>;
    if tm < 0.5 {
        mapped = _nux_tonemap_agx(exposed);
    } else if tm < 1.5 {
        mapped = _nux_tonemap_aces(exposed);
    } else {
        mapped = clamp(exposed, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let srgb = pow(max(mapped, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    let out_alpha = select(1.0, clamp(mat.alpha, 0.0, 1.0), alpha_mode >= 1.5);
    return vec4<f32>(srgb, out_alpha);
}
"#;

const MATERIAL3D_LIGHTING_AND_SHADE_PRELUDE: &str = r#"fn _nux_unpack_depth(rgb: vec3<f32>) -> f32 {
    return dot(rgb, vec3<f32>(1.0, 1.0 / 255.0, 1.0 / 65025.0));
}

fn _nux_sample_shadow(world_pos: vec3<f32>) -> f32 {
    if nux.shadow_params.x <= 0.5 || nux.shadow_params.w <= 0.5 {
        return 1.0;
    }
    let light_clip = nux.shadow_view_proj * vec4<f32>(world_pos, 1.0);
    let inv_w = select(1.0, 1.0 / light_clip.w, abs(light_clip.w) > 1e-6);
    let ndc = light_clip.xyz * inv_w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let half_t = nux.shadow_params.z * 0.5;
    let uv0 = clamp(uv + vec2<f32>(-half_t, -half_t), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv1 = clamp(uv + vec2<f32>(half_t, -half_t), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv2 = clamp(uv + vec2<f32>(-half_t, half_t), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv3 = clamp(uv + vec2<f32>(half_t, half_t), vec2<f32>(0.0), vec2<f32>(1.0));

    let d0 = _nux_unpack_depth(textureSampleLevel(nux_shadow_tex, nux_shadow_sampler, uv0, 0.0).rgb);
    let d1 = _nux_unpack_depth(textureSampleLevel(nux_shadow_tex, nux_shadow_sampler, uv1, 0.0).rgb);
    let d2 = _nux_unpack_depth(textureSampleLevel(nux_shadow_tex, nux_shadow_sampler, uv2, 0.0).rgb);
    let d3 = _nux_unpack_depth(textureSampleLevel(nux_shadow_tex, nux_shadow_sampler, uv3, 0.0).rgb);

    let in_bounds = uv.x >= 0.0 && uv.x <= 1.0 && uv.y >= 0.0 && uv.y <= 1.0 && ndc.z >= 0.0 && ndc.z <= 1.0;
    let cmp_depth = ndc.z - nux.shadow_params.y;
    let lit0 = select(0.0, 1.0, cmp_depth <= d0);
    let lit1 = select(0.0, 1.0, cmp_depth <= d1);
    let lit2 = select(0.0, 1.0, cmp_depth <= d2);
    let lit3 = select(0.0, 1.0, cmp_depth <= d3);
    let pcf = (lit0 + lit1 + lit2 + lit3) * 0.25;
    return select(1.0, pcf, in_bounds);
}

fn _nux_ggx_distribution(ndoth: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = a * a;
    let d = (ndoth * ndoth) * (a2 - 1.0) + 1.0;
    return a2 / (3.14159265 * d * d + 0.0001);
}

fn _nux_schlick_fresnel(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    let t = clamp(1.0 - cos_theta, 0.0, 1.0);
    let t2 = t * t;
    return f0 + (vec3<f32>(1.0) - f0) * (t2 * t2 * t);
}

fn _nux_smith_g1(ndotx: f32, k: f32) -> f32 {
    return ndotx / (ndotx * (1.0 - k) + k + 0.0001);
}

fn _nux_eval_light(
    n: vec3<f32>,
    v: vec3<f32>,
    l: vec3<f32>,
    radiance: vec3<f32>,
    albedo: vec3<f32>,
    metallic: f32,
    roughness: f32,
    f0: vec3<f32>,
) -> vec3<f32> {
    let ndotl = max(dot(n, l), 0.0);
    if ndotl <= 0.0 {
        return vec3<f32>(0.0);
    }
    let h = normalize(v + l);
    let ndotv = max(dot(n, v), 0.001);
    let ndoth = max(dot(n, h), 0.0);
    let vdoth = max(dot(v, h), 0.0);

    let d = _nux_ggx_distribution(ndoth, roughness);
    let f = _nux_schlick_fresnel(vdoth, f0);
    let r = roughness + 1.0;
    let k = (r * r) / 8.0;
    let g = _nux_smith_g1(ndotv, k) * _nux_smith_g1(ndotl, k);

    let spec = (d * g * f) / (4.0 * ndotv * ndotl + 0.001);
    let kd = (vec3<f32>(1.0) - f) * (1.0 - metallic);
    let diff = kd * albedo / 3.14159265;
    return (diff + spec) * radiance * ndotl;
}

fn _nux_shade_material(world_pos: vec3<f32>, mat: NuxMaterialOut, shadow_vis: f32) -> vec4<f32> {
    let alpha_mode = nux.surface.w;
    let cutoff = nux.surface.y;
    if alpha_mode > 0.5 && alpha_mode < 1.5 && mat.alpha < cutoff {
        discard;
    }

    var color = vec3<f32>(0.0, 0.0, 0.0);
    if mat.unlit > 0.5 {
        color = mat.albedo + mat.emissive;
    } else {
        let n_len = length(mat.normal);
        let n = select(vec3<f32>(0.0, 1.0, 0.0), mat.normal / n_len, n_len > 1e-6);
        let to_eye = nux.camera_pos.xyz - world_pos;
        let v_len = length(to_eye);
        let v = select(vec3<f32>(0.0, 0.0, 1.0), to_eye / v_len, v_len > 1e-6);
        let metallic = clamp(mat.metallic, 0.0, 1.0);
        let roughness = clamp(mat.roughness, 0.06, 1.0);
        let albedo = max(mat.albedo, vec3<f32>(0.0));
        let f0 = mix(vec3<f32>(0.04), albedo, metallic);

        var has_shadow_light: bool = false;
        for (var i: i32 = 0; i < 4; i = i + 1) {
            let light = nux.lights[i];
            let kind = light.pos_type.w;
            if kind > 0.5 && kind < 1.5 {
                let d_len = length(light.dir_range.xyz);
                let l = select(vec3<f32>(0.0, 1.0, 0.0), -light.dir_range.xyz / d_len, d_len > 1e-6);
                let casts = light.spot_params.z > 0.5;
                if casts {
                    has_shadow_light = true;
                }
                let vis = select(1.0, shadow_vis, casts);
                color += _nux_eval_light(n, v, l, light.color_int.rgb * light.color_int.w, albedo, metallic, roughness, f0) * vis;
            } else if kind >= 1.5 && kind < 2.5 {
                let to_l = light.pos_type.xyz - world_pos;
                let dist = length(to_l);
                let range = max(light.dir_range.w, 0.001);
                if dist < range {
                    let l = select(vec3<f32>(0.0, 1.0, 0.0), to_l / dist, dist > 1e-5);
                    let d_over_r = clamp(dist / range, 0.0, 1.0);
                    let d2 = d_over_r * d_over_r;
                    let win = max(1.0 - d2 * d2, 0.0);
                    let atten = (win * win) / (dist * dist + 1.0);
                    color += _nux_eval_light(n, v, l, light.color_int.rgb * light.color_int.w * atten, albedo, metallic, roughness, f0);
                }
            } else if kind >= 2.5 && kind < 3.5 {
                let to_l = light.pos_type.xyz - world_pos;
                let dist = length(to_l);
                let range = max(light.dir_range.w, 0.001);
                if dist < range {
                    let l = select(vec3<f32>(0.0, 1.0, 0.0), to_l / dist, dist > 1e-5);
                    let d_over_r = clamp(dist / range, 0.0, 1.0);
                    let d2 = d_over_r * d_over_r;
                    let win = max(1.0 - d2 * d2, 0.0);
                    let atten = (win * win) / (dist * dist + 1.0);
                    let dir_len = length(light.dir_range.xyz);
                    let spot_dir = select(vec3<f32>(0.0, -1.0, 0.0), light.dir_range.xyz / dir_len, dir_len > 1e-6);
                    let cos_theta = dot(-l, spot_dir);
                    let cos_outer = light.spot_params.x;
                    let cos_inner = max(light.spot_params.y, cos_outer + 0.0001);
                    let cone = clamp((cos_theta - cos_outer) / (cos_inner - cos_outer), 0.0, 1.0);
                    let cone_smooth = cone * cone * (3.0 - 2.0 * cone);
                    let casts = light.spot_params.z > 0.5;
                    if casts {
                        has_shadow_light = true;
                    }
                    let vis = select(1.0, shadow_vis, casts);
                    color += _nux_eval_light(n, v, l, light.color_int.rgb * light.color_int.w * atten * cone_smooth, albedo, metallic, roughness, f0) * vis;
                }
            }
        }

        let l_key = normalize(vec3<f32>(0.6, 0.85, 0.7));
        let l_fill = normalize(vec3<f32>(-0.8, 0.25, 0.5));
        let l_rim = normalize(vec3<f32>(0.0, 0.7, -0.85));
        let key_vis = select(shadow_vis, 1.0, has_shadow_light);
        color += _nux_eval_light(n, v, l_key, nux.key_color.rgb * nux.key_color.w, albedo, metallic, roughness, f0) * key_vis;
        color += _nux_eval_light(n, v, l_fill, nux.fill_color.rgb * nux.fill_color.w, albedo, metallic, roughness, f0);
        color += _nux_eval_light(n, v, l_rim, nux.rim_color.rgb * nux.rim_color.w, albedo, metallic, roughness, f0);

        let up = clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
        let hemi = mix(nux.fill_color.rgb * 0.16, nux.rim_color.rgb * 0.34, up);
        let fresnel = _nux_schlick_fresnel(max(dot(n, v), 0.0), f0);
        let env_spec = fresnel * hemi * (1.0 - roughness * 0.65);
        let env_diff = (1.0 - metallic) * albedo * hemi * 0.55;
        color += (env_diff + env_spec) * clamp(mat.ao, 0.0, 1.0) + mat.emissive;
    }

    let exposed = color * nux.camera_pos.w;
    let tm = nux.surface.z;
    var mapped: vec3<f32>;
    if tm < 0.5 {
        mapped = _nux_tonemap_agx(exposed);
    } else if tm < 1.5 {
        mapped = _nux_tonemap_aces(exposed);
    } else {
        mapped = clamp(exposed, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let srgb = pow(max(mapped, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    let out_alpha = select(1.0, clamp(mat.alpha, 0.0, 1.0), alpha_mode >= 1.5);
    return vec4<f32>(srgb, out_alpha);
}
"#;

const MATERIAL3D_VERTEX_WRAPPERS_NO_VS: &str = r#"@vertex
fn vs_main(in: NuxVertexIn3d) -> NuxVertexOut3d {
    var out: NuxVertexOut3d;
    let wp = nux.model * vec4<f32>(in.position, 1.0);
    out.clip_pos = nux.view_proj * wp;
    out.world_pos = wp.xyz;
    out.world_normal = _nux_transform_normal(nux.model, in.normal);
    out.uv = in.uv;
    out.color = in.color;
    out.uv1 = in.uv1;
    out.instance_color = vec4<f32>(1.0, 1.0, 1.0, 1.0);
    out.instance_custom = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    return out;
}

@vertex
fn vs_main_instanced(in: NuxVertexIn3d, inst: NuxInstanceIn3d) -> NuxVertexOut3d {
    let inst_model = _nux_reconstruct_instance_model(inst.inst_row0, inst.inst_row1, inst.inst_row2);
    let model = inst_model * nux.model;
    var out: NuxVertexOut3d;
    let wp = model * vec4<f32>(in.position, 1.0);
    out.clip_pos = nux.view_proj * wp;
    out.world_pos = wp.xyz;
    out.world_normal = _nux_transform_normal(model, in.normal);
    out.uv = in.uv;
    out.color = in.color;
    out.uv1 = in.uv1;
    out.instance_color = inst.inst_color;
    out.instance_custom = inst.inst_custom;
    return out;
}

@vertex
fn vs_main_deformed(in: NuxVertexIn3d, skin: NuxSkinIn3d, @builtin(vertex_index) vid: u32) -> NuxVertexOut3d {
    var pos = in.position;
    var norm = in.normal;
    let base_norm = in.normal;
    var norm_modified: bool = false;
    let morph_count = min(nux_deform.deform_info.x, 64u);
    for (var i: u32 = 0u; i < morph_count; i = i + 1u) {
        let m = nux_deform.active_morphs[i];
        let w = m.x;
        if m.y >= 0.0 {
            pos += _nux_fetch_morph_delta(u32(m.y) + vid) * w;
        }
        if m.z >= 0.0 {
            norm += _nux_fetch_morph_delta(u32(m.z) + vid) * w;
            norm_modified = true;
        }
    }
    if norm_modified {
        let nlen = length(norm);
        if nlen > 1e-6 {
            norm = norm / nlen;
        } else {
            let blen = length(base_norm);
            norm = select(vec3<f32>(0.0, 1.0, 0.0), base_norm, blen > 1e-6);
        }
    }
    if nux_deform.deform_info.y != 0u {
        let w_sum = abs(skin.weights.x) + abs(skin.weights.y) + abs(skin.weights.z) + abs(skin.weights.w);
        if w_sum > 0.0 {
            let j0 = min(skin.joints.x, 127u) * 3u;
            let j1 = min(skin.joints.y, 127u) * 3u;
            let j2 = min(skin.joints.z, 127u) * 3u;
            let j3 = min(skin.joints.w, 127u) * 3u;
            let r0 = nux_deform.joints[j0] * skin.weights.x
                   + nux_deform.joints[j1] * skin.weights.y
                   + nux_deform.joints[j2] * skin.weights.z
                   + nux_deform.joints[j3] * skin.weights.w;
            let r1 = nux_deform.joints[j0 + 1u] * skin.weights.x
                   + nux_deform.joints[j1 + 1u] * skin.weights.y
                   + nux_deform.joints[j2 + 1u] * skin.weights.z
                   + nux_deform.joints[j3 + 1u] * skin.weights.w;
            let r2 = nux_deform.joints[j0 + 2u] * skin.weights.x
                   + nux_deform.joints[j1 + 2u] * skin.weights.y
                   + nux_deform.joints[j2 + 2u] * skin.weights.z
                   + nux_deform.joints[j3 + 2u] * skin.weights.w;
            let skin_mat = _nux_reconstruct_instance_model(r0, r1, r2);
            pos = (skin_mat * vec4<f32>(pos, 1.0)).xyz;
            norm = _nux_transform_normal(skin_mat, norm);
        }
    }
    var out: NuxVertexOut3d;
    let wp = nux.model * vec4<f32>(pos, 1.0);
    out.clip_pos = nux.view_proj * wp;
    out.world_pos = wp.xyz;
    out.world_normal = _nux_transform_normal(nux.model, norm);
    out.uv = in.uv;
    out.color = in.color;
    out.uv1 = in.uv1;
    out.instance_color = vec4<f32>(1.0, 1.0, 1.0, 1.0);
    out.instance_custom = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    return out;
}
"#;

const MATERIAL3D_VERTEX_WRAPPERS_WITH_VS: &str = r#"@vertex
fn vs_main(in: NuxVertexIn3d) -> NuxVertexOut3d {
    let v_in = NuxVert3d(
        in.position,
        in.normal,
        in.uv,
        in.color,
        in.uv1,
        vec4<f32>(1.0, 1.0, 1.0, 1.0),
        vec4<f32>(0.0, 0.0, 0.0, 0.0),
    );
    let v = vs_material(v_in);
    var out: NuxVertexOut3d;
    let wp = nux.model * vec4<f32>(v.position, 1.0);
    out.clip_pos = nux.view_proj * wp;
    out.world_pos = wp.xyz;
    out.world_normal = _nux_transform_normal(nux.model, v.normal);
    out.uv = v.uv;
    out.color = v.color;
    out.uv1 = v.uv1;
    out.instance_color = v.instance_color;
    out.instance_custom = v.instance_custom;
    return out;
}

@vertex
fn vs_main_instanced(in: NuxVertexIn3d, inst: NuxInstanceIn3d) -> NuxVertexOut3d {
    let inst_model = _nux_reconstruct_instance_model(inst.inst_row0, inst.inst_row1, inst.inst_row2);
    let model = inst_model * nux.model;
    let v_in = NuxVert3d(
        in.position,
        in.normal,
        in.uv,
        in.color,
        in.uv1,
        inst.inst_color,
        inst.inst_custom,
    );
    let v = vs_material(v_in);
    var out: NuxVertexOut3d;
    let wp = model * vec4<f32>(v.position, 1.0);
    out.clip_pos = nux.view_proj * wp;
    out.world_pos = wp.xyz;
    out.world_normal = _nux_transform_normal(model, v.normal);
    out.uv = v.uv;
    out.color = v.color;
    out.uv1 = v.uv1;
    out.instance_color = v.instance_color;
    out.instance_custom = v.instance_custom;
    return out;
}

@vertex
fn vs_main_deformed(in: NuxVertexIn3d, skin: NuxSkinIn3d, @builtin(vertex_index) vid: u32) -> NuxVertexOut3d {
    var pos = in.position;
    var norm = in.normal;
    let base_norm = in.normal;
    var norm_modified: bool = false;
    let morph_count = min(nux_deform.deform_info.x, 64u);
    for (var i: u32 = 0u; i < morph_count; i = i + 1u) {
        let m = nux_deform.active_morphs[i];
        let w = m.x;
        if m.y >= 0.0 {
            pos += _nux_fetch_morph_delta(u32(m.y) + vid) * w;
        }
        if m.z >= 0.0 {
            norm += _nux_fetch_morph_delta(u32(m.z) + vid) * w;
            norm_modified = true;
        }
    }
    if norm_modified {
        let nlen = length(norm);
        if nlen > 1e-6 {
            norm = norm / nlen;
        } else {
            let blen = length(base_norm);
            norm = select(vec3<f32>(0.0, 1.0, 0.0), base_norm, blen > 1e-6);
        }
    }
    if nux_deform.deform_info.y != 0u {
        let w_sum = abs(skin.weights.x) + abs(skin.weights.y) + abs(skin.weights.z) + abs(skin.weights.w);
        if w_sum > 0.0 {
            let j0 = min(skin.joints.x, 127u) * 3u;
            let j1 = min(skin.joints.y, 127u) * 3u;
            let j2 = min(skin.joints.z, 127u) * 3u;
            let j3 = min(skin.joints.w, 127u) * 3u;
            let r0 = nux_deform.joints[j0] * skin.weights.x
                   + nux_deform.joints[j1] * skin.weights.y
                   + nux_deform.joints[j2] * skin.weights.z
                   + nux_deform.joints[j3] * skin.weights.w;
            let r1 = nux_deform.joints[j0 + 1u] * skin.weights.x
                   + nux_deform.joints[j1 + 1u] * skin.weights.y
                   + nux_deform.joints[j2 + 1u] * skin.weights.z
                   + nux_deform.joints[j3 + 1u] * skin.weights.w;
            let r2 = nux_deform.joints[j0 + 2u] * skin.weights.x
                   + nux_deform.joints[j1 + 2u] * skin.weights.y
                   + nux_deform.joints[j2 + 2u] * skin.weights.z
                   + nux_deform.joints[j3 + 2u] * skin.weights.w;
            let skin_mat = _nux_reconstruct_instance_model(r0, r1, r2);
            pos = (skin_mat * vec4<f32>(pos, 1.0)).xyz;
            norm = _nux_transform_normal(skin_mat, norm);
        }
    }
    let v_in = NuxVert3d(
        pos,
        norm,
        in.uv,
        in.color,
        in.uv1,
        vec4<f32>(1.0, 1.0, 1.0, 1.0),
        vec4<f32>(0.0, 0.0, 0.0, 0.0),
    );
    let v = vs_material(v_in);
    var out: NuxVertexOut3d;
    let wp = nux.model * vec4<f32>(v.position, 1.0);
    out.clip_pos = nux.view_proj * wp;
    out.world_pos = wp.xyz;
    out.world_normal = _nux_transform_normal(nux.model, v.normal);
    out.uv = v.uv;
    out.color = v.color;
    out.uv1 = v.uv1;
    out.instance_color = v.instance_color;
    out.instance_custom = v.instance_custom;
    return out;
}
"#;

fn append_material3d_fragment_wrapper(
    out: &mut String,
    uses_pbr_default: bool,
    statically_unlit: bool,
) {
    out.push_str(
        "@fragment\nfn fs_main(in: NuxVertexOut3d, @builtin(front_facing) is_front: bool) -> @location(0) vec4<f32> {\n",
    );
    if uses_pbr_default {
        out.push_str(
            r#"    let base_uv = _nux_transform_uv(_nux_select_uv(in.uv, in.uv1, nux.uv_sets.x), nux.base_uv_xform, nux.uv_rotations.x);
    let mr_uv = _nux_transform_uv(_nux_select_uv(in.uv, in.uv1, nux.uv_sets.y), nux.mr_uv_xform, nux.uv_rotations.y);
    let em_uv = _nux_transform_uv(_nux_select_uv(in.uv, in.uv1, nux.uv_sets.z), nux.emissive_uv_xform, nux.uv_rotations.z);
    let normal_uv = _nux_transform_uv(_nux_select_uv(in.uv, in.uv1, nux.uv_sets.w), nux.normal_uv_xform, nux.uv_rotations.w);
    let occ_uv = _nux_transform_uv(_nux_select_uv(in.uv, in.uv1, nux.pbr_extra.w), nux.occlusion_uv_xform, nux.pbr_extra.x);

    _nux_base_sample = textureSample(nux_base_color_tex, nux_base_color_sampler, base_uv);
    _nux_mr_sample = textureSample(nux_mr_tex, nux_mr_sampler, mr_uv);
    _nux_em_sample = textureSample(nux_emissive_tex, nux_emissive_sampler, em_uv);
    _nux_normal_sample = textureSample(nux_normal_tex, nux_normal_sampler, normal_uv);
    _nux_occ_sample = textureSample(nux_occlusion_tex, nux_occlusion_sampler, occ_uv);

    _nux_dp1 = dpdx(in.world_pos);
    _nux_dp2 = dpdy(in.world_pos);
    _nux_duv1 = dpdx(normal_uv);
    _nux_duv2 = dpdy(normal_uv);

"#,
        );
    }
    if !statically_unlit {
        out.push_str("    let shadow_vis = _nux_sample_shadow(in.world_pos);\n");
    }
    out.push_str(
        r#"    let frag = NuxFrag3d(
        in.world_pos,
        in.world_normal,
        in.uv,
        in.uv1,
        in.color,
        in.instance_color,
        in.instance_custom,
        nux.time,
        is_front,
    );
    let mat = fs_material(frag);
"#,
    );
    if statically_unlit {
        out.push_str("    return _nux_shade_material_unlit(mat);\n}\n");
    } else {
        out.push_str("    return _nux_shade_material(in.world_pos, mat, shadow_vis);\n}\n");
    }
}

/// WGSL `blankspace` (Unicode `Pattern_White_Space`) per WGSL spec §16.2 / Naga lexer.
#[inline]
const fn is_wgsl_blankspace(c: char) -> bool {
    matches!(
        c,
        '\u{0020}'
            | '\u{0009}'..='\u{000d}'
            | '\u{0085}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

/// WGSL `line_break` (comment terminators for `//`) per WGSL spec §16.2 / Naga lexer.
#[inline]
const fn is_wgsl_line_break(c: char) -> bool {
    matches!(c, '\u{000a}'..='\u{000d}' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

/// Conservatively checks whether comment-stripped authored `Material3d` WGSL
/// could construct a `NuxMaterialOut` with `unlit != 1.0` or overwrite `.unlit`.
///
/// Returns `false` only when every occurrence of `NuxMaterialOut` sits in a
/// return-type position (`-> NuxMaterialOut`) and `.unlit` is never accessed,
/// which together with `!contains_ident(code, "nux_pbr_default")` and
/// `contains_ident(code, "nux_unlit")` guarantees every `fs_material` return
/// carries `mat.unlit == 1.0`.
fn code_can_produce_lit_material_out(code: &str) -> bool {
    let bytes = code.as_bytes();
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';

    let target_ty = b"NuxMaterialOut";
    let mut i = 0;
    while i + target_ty.len() <= bytes.len() {
        if &bytes[i..i + target_ty.len()] == target_ty {
            let left_ok = i == 0 || !is_ident(bytes[i - 1]);
            let right_ok =
                i + target_ty.len() == bytes.len() || !is_ident(bytes[i + target_ty.len()]);
            if left_ok && right_ok {
                let prefix = code[..i].trim_end_matches(is_wgsl_blankspace);
                if !prefix.ends_with("->") {
                    return true;
                }
            }
        }
        i += 1;
    }

    let target_field = b"unlit";
    let mut j = 0;
    while j + target_field.len() <= bytes.len() {
        if &bytes[j..j + target_field.len()] == target_field {
            let left_ok = j == 0 || !is_ident(bytes[j - 1]);
            let right_ok =
                j + target_field.len() == bytes.len() || !is_ident(bytes[j + target_field.len()]);
            if left_ok && right_ok {
                let prefix = code[..j].trim_end_matches(is_wgsl_blankspace);
                if prefix.ends_with('.') {
                    return true;
                }
            }
        }
        j += 1;
    }

    false
}

/// Strip `//` line comments and `/* ... */` block comments (preserving newlines)
/// so lightweight structural probes cannot be fooled by commented-out declarations.
pub(crate) fn strip_wgsl_comments(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    let mut block_depth = 0u32;
    while i < bytes.len() {
        if block_depth > 0 {
            if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                block_depth += 1;
                i += 2;
            } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                block_depth -= 1;
                i += 2;
            } else {
                let ch = source[i..].chars().next().unwrap_or('\0');
                if is_wgsl_line_break(ch) {
                    out.push(ch);
                }
                i += ch.len_utf8();
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() {
                let ch = source[i..].chars().next().unwrap_or('\0');
                if is_wgsl_line_break(ch) {
                    break;
                }
                i += ch.len_utf8();
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            block_depth = 1;
            out.push(' ');
            i += 2;
            continue;
        }
        let ch = source[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub(crate) fn contains_ident(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let nbytes = needle.as_bytes();
    if nbytes.is_empty() || bytes.len() < nbytes.len() {
        return false;
    }
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut i = 0;
    while i + nbytes.len() <= bytes.len() {
        if &bytes[i..i + nbytes.len()] == nbytes {
            let left_ok = i == 0 || !is_ident(bytes[i - 1]);
            let right_ok =
                i + nbytes.len() == bytes.len() || !is_ident(bytes[i + nbytes.len()]);
            if left_ok && right_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

pub(crate) fn has_struct_named(code_no_comments: &str, name: &str) -> bool {
    let mut rest = code_no_comments;
    while let Some(pos) = rest.find("struct") {
        let before_ok = pos == 0
            || !(rest.as_bytes()[pos - 1].is_ascii_alphanumeric()
                || rest.as_bytes()[pos - 1] == b'_');
        rest = &rest[pos + "struct".len()..];
        if !before_ok {
            continue;
        }
        let trimmed = rest.trim_start();
        if let Some(after_name) = trimmed.strip_prefix(name) {
            let next_ok = after_name
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_whitespace() || b == b'{');
            if next_ok {
                return true;
            }
        }
    }
    false
}

pub(crate) fn has_fn_decl(code_no_comments: &str, name: &str) -> bool {
    let mut rest = code_no_comments;
    while let Some(pos) = rest.find("fn") {
        let before_ok = pos == 0
            || !(rest.as_bytes()[pos - 1].is_ascii_alphanumeric()
                || rest.as_bytes()[pos - 1] == b'_');
        let after_kw = &rest[pos + 2..];
        rest = after_kw;
        if !before_ok {
            continue;
        }
        let Some(first) = after_kw.bytes().next() else {
            break;
        };
        if !first.is_ascii_whitespace() {
            continue;
        }
        let trimmed = after_kw.trim_start();
        if let Some(after_name) = trimmed.strip_prefix(name) {
            let after_ws = after_name.trim_start();
            if after_ws.starts_with('(') {
                return true;
            }
        }
    }
    false
}

pub(crate) fn has_struct_inputs(code_no_comments: &str) -> bool {
    has_struct_named(code_no_comments, "Inputs")
}

pub(crate) fn has_explicit_input_uniform(code_no_comments: &str) -> bool {
    // Check if the author already declared `var<uniform> input: Inputs`.
    let compact: String = code_no_comments
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    compact.contains("var<uniform>input:Inputs")
}

pub(crate) fn has_vertex_entry(code_no_comments: &str) -> bool {
    let compact: String = code_no_comments
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    compact.contains("@vertex")
}

pub(crate) fn has_fragment_entry(code_no_comments: &str) -> bool {
    let compact: String = code_no_comments
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    compact.contains("@fragment")
}

pub(crate) fn has_compute_entry(code_no_comments: &str) -> bool {
    let compact: String = code_no_comments
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    compact.contains("@compute")
}

fn parse_hex_color(hex: &str) -> Option<[f32; 4]> {
    let hex = hex.strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let parse_pair = |s: &str| u8::from_str_radix(s, 16).ok().map(|v| f32::from(v) / 255.0);
    let parse_nibble = |s: &str| {
        u8::from_str_radix(s, 16)
            .ok()
            .map(|v| f32::from(v * 17) / 255.0)
    };
    match hex.len() {
        3 => Some([
            parse_nibble(&hex[0..1])?,
            parse_nibble(&hex[1..2])?,
            parse_nibble(&hex[2..3])?,
            1.0,
        ]),
        4 => Some([
            parse_nibble(&hex[0..1])?,
            parse_nibble(&hex[1..2])?,
            parse_nibble(&hex[2..3])?,
            parse_nibble(&hex[3..4])?,
        ]),
        6 => Some([
            parse_pair(&hex[0..2])?,
            parse_pair(&hex[2..4])?,
            parse_pair(&hex[4..6])?,
            1.0,
        ]),
        8 => Some([
            parse_pair(&hex[0..2])?,
            parse_pair(&hex[2..4])?,
            parse_pair(&hex[4..6])?,
            parse_pair(&hex[6..8])?,
        ]),
        _ => None,
    }
}

fn parse_default_value(raw: &str) -> Result<([f32; 4], bool, bool), ShaderAssemblyError> {
    if raw.starts_with('#') {
        let rgba = parse_hex_color(raw).ok_or_else(|| {
            ShaderAssemblyError(format!("invalid hex color default '{raw}' in Inputs doc comment"))
        })?;
        return Ok((rgba, true, false));
    }
    if raw == "true" {
        return Ok(([1.0, 0.0, 0.0, 0.0], false, true));
    }
    if raw == "false" {
        return Ok(([0.0, 0.0, 0.0, 0.0], false, true));
    }
    let parts: Vec<&str> = raw.split(',').collect();
    if parts.is_empty() || parts.len() > 4 {
        return Err(ShaderAssemblyError(format!(
            "default '{raw}' must have 1 to 4 numeric components"
        )));
    }
    let mut values = [0.0f32; 4];
    for (idx, part) in parts.iter().enumerate() {
        let v: f32 = part.trim().parse().map_err(|_| {
            ShaderAssemblyError(format!(
                "invalid numeric default component '{part}' in '{raw}'"
            ))
        })?;
        if !v.is_finite() {
            return Err(ShaderAssemblyError(format!(
                "default '{raw}' must be finite"
            )));
        }
        values[idx] = v;
    }
    Ok((values, false, false))
}

fn parse_range(raw: &str) -> Result<(f32, f32), ShaderAssemblyError> {
    let (lo_s, hi_s) = raw.split_once("..").ok_or_else(|| {
        ShaderAssemblyError(format!("range '{raw}' must use 'min..max' syntax"))
    })?;
    let lo: f32 = lo_s.trim().parse().map_err(|_| {
        ShaderAssemblyError(format!("invalid range lower bound '{lo_s}' in '{raw}'"))
    })?;
    let hi: f32 = hi_s.trim().parse().map_err(|_| {
        ShaderAssemblyError(format!("invalid range upper bound '{hi_s}' in '{raw}'"))
    })?;
    if !lo.is_finite() || !hi.is_finite() || lo > hi {
        return Err(ShaderAssemblyError(format!(
            "range '{raw}' must have finite bounds with min <= max"
        )));
    }
    Ok((lo, hi))
}

/// Parse `///` metadata doc comments on fields inside `struct Inputs { ... }`.
pub(crate) fn parse_inputs_annotations(
    source: &str,
) -> Result<BTreeMap<String, InputFieldAnnotation>, ShaderAssemblyError> {
    let mut annotations = BTreeMap::new();
    let lines: Vec<&str> = source.lines().collect();
    let mut in_inputs = false;
    let mut brace_depth = 0i32;
    let mut pending = InputFieldAnnotation::default();
    let mut has_pending = false;

    for line in lines {
        let trimmed = line.trim();
        if !in_inputs {
            // Find `struct Inputs` outside line comments.
            if !trimmed.starts_with("//") {
                if let Some(idx) = trimmed.find("struct") {
                    let after = trimmed[idx + "struct".len()..].trim_start();
                    if let Some(after_name) = after.strip_prefix("Inputs") {
                        let boundary_ok = after_name
                            .bytes()
                            .next()
                            .is_none_or(|b| b.is_ascii_whitespace() || b == b'{');
                        if boundary_ok {
                            in_inputs = true;
                            for ch in after_name.chars() {
                                if ch == '{' {
                                    brace_depth += 1;
                                } else if ch == '}' {
                                    brace_depth -= 1;
                                }
                            }
                            if brace_depth <= 0 && after_name.contains('}') {
                                break;
                            }
                        }
                    }
                }
            }
            continue;
        }

        if brace_depth == 0 {
            for ch in trimmed.chars() {
                if ch == '{' {
                    brace_depth += 1;
                }
            }
            continue;
        }

        if let Some(doc) = trimmed.strip_prefix("///") {
            has_pending = true;
            for token in doc.split_whitespace() {
                if token == "color" {
                    pending.is_color = true;
                } else if token == "bool" {
                    pending.is_bool = true;
                } else if let Some(raw) = token.strip_prefix("default=") {
                    let (vals, is_hex, is_bool) = parse_default_value(raw)?;
                    pending.default = Some(vals);
                    if is_hex {
                        pending.is_color = true;
                    }
                    if is_bool {
                        pending.is_bool = true;
                    }
                } else if let Some(raw) = token.strip_prefix("range=") {
                    pending.range = Some(parse_range(raw)?);
                } else {
                    return Err(ShaderAssemblyError(format!(
                        "unknown Inputs doc directive '{token}' (expected 'color', 'bool', 'default=...', or 'range=min..max')"
                    )));
                }
            }
            continue;
        }

        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }

        // Update brace depth; exit struct when closing brace is encountered.
        let code_part = trimmed.split("//").next().unwrap_or("").trim();
        if code_part.contains('}') {
            break;
        }

        // Allow standalone attribute lines (e.g. `@align(16)`) between `///` doc comments
        // and the field declaration without losing or misattaching the pending annotation.
        if code_part.starts_with('@') && !code_part.contains(':') {
            continue;
        }

        if let Some((field_lhs, _rhs)) = code_part.split_once(':') {
            let field_name = strip_leading_wgsl_attributes(field_lhs).trim();
            if has_pending {
                let ann = std::mem::take(&mut pending);
                has_pending = false;
                if !field_name.is_empty()
                    && field_name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    annotations.insert(field_name.to_string(), ann);
                }
            }
        }
    }

    Ok(annotations)
}

/// Strip leading WGSL attributes like `@align(16) @size(16)` from a member declaration LHS.
fn strip_leading_wgsl_attributes(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        let Some(after_at) = s.strip_prefix('@') else {
            return s;
        };
        let ident_len = after_at
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        if ident_len == 0 {
            return s;
        }
        let rest = after_at[ident_len..].trim_start();
        if let Some(after_lparen) = rest.strip_prefix('(') {
            let mut depth = 1u32;
            let mut consumed = 0usize;
            for (idx, ch) in after_lparen.char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            consumed = idx + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if depth != 0 {
                return s;
            }
            s = &after_lparen[consumed..];
        } else {
            s = rest;
        }
    }
}

/// Split top-level semicolon-terminated WGSL declarations (ignoring `{ ... }` bodies).
fn top_level_statements(code_no_comments: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (idx, ch) in code_no_comments.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth = (depth - 1).max(0);
                if depth == 0 {
                    start = idx + 1;
                }
            }
            ';' if depth == 0 => {
                let stmt = code_no_comments[start..idx].trim();
                if !stmt.is_empty() {
                    out.push(stmt);
                }
                start = idx + 1;
            }
            _ => {}
        }
    }
    out
}

/// Parse a `var [<...>] <name> : <type>` suffix from a top-level WGSL statement.
fn parse_var_decl(stmt: &str) -> Option<(&str, &str)> {
    let bytes = stmt.as_bytes();
    let mut i = 0usize;
    while i + 3 <= bytes.len() {
        if &bytes[i..i + 3] == b"var" {
            let left_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let right_ok = i + 3 == bytes.len()
                || !(bytes[i + 3].is_ascii_alphanumeric() || bytes[i + 3] == b'_');
            if left_ok && right_ok {
                let mut rest = stmt[i + 3..].trim_start();
                // Skip optional `<address_space, access_mode>` template.
                if let Some(after_lt) = rest.strip_prefix('<') {
                    let mut depth = 1u32;
                    let mut end = None;
                    for (idx, ch) in after_lt.char_indices() {
                        match ch {
                            '<' => depth += 1,
                            '>' => {
                                depth -= 1;
                                if depth == 0 {
                                    end = Some(idx + 1);
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    rest = after_lt[end?..].trim_start();
                }
                let (name_part, ty_part) = rest.split_once(':')?;
                let name = name_part.trim();
                if !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    return Some((name, ty_part.trim()));
                }
                return None;
            }
        }
        i += 1;
    }
    None
}

/// Extract user-declared `@group(1) @binding(b) var <name>: texture_2d<f32>` bindings
/// across single- or multi-line declarations so each user texture gets its own paired
/// sampler (`<name>_sampler` at binding `b + 8`), satisfying WebGL2's 1:1 combined
/// texture-sampler constraint.
fn find_group1_textures(code_no_comments: &str) -> Vec<(u32, String)> {
    let mut found = Vec::new();
    for stmt in top_level_statements(code_no_comments) {
        let compact: String = stmt.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        if !compact.contains("@group(1)") {
            continue;
        }
        let Some(after_b) = compact.split("@binding(").nth(1) else {
            continue;
        };
        let Some((b_str, _)) = after_b.split_once(')') else {
            continue;
        };
        let Ok(binding) = b_str.parse::<u32>() else {
            continue;
        };
        if !(1..=7).contains(&binding) {
            continue;
        }
        let Some((name, ty)) = parse_var_decl(stmt) else {
            continue;
        };
        let ty_compact: String = ty.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        if ty_compact.starts_with("texture_2d<") {
            found.push((binding, name.to_string()));
        }
    }
    found
}

fn has_explicit_sampler(code_no_comments: &str, sampler_name: &str) -> bool {
    top_level_statements(code_no_comments)
        .into_iter()
        .filter_map(parse_var_decl)
        .any(|(name, _)| name == sampler_name)
}

/// Split leading WGSL global directives (`enable ...;`, `requires ...;`, `diagnostic(...);`)
/// from the remainder of an authored module so they stay before the generated prelude.
fn split_leading_wgsl_directives(authored: &str) -> (&str, &str) {
    let bytes = authored.as_bytes();
    let mut pos = 0usize;
    let mut directive_end = 0usize;

    loop {
        // Skip leading whitespace and comments.
        loop {
            while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos + 1 < bytes.len() && bytes[pos] == b'/' && bytes[pos + 1] == b'/' {
                while pos < bytes.len() && bytes[pos] != b'\n' {
                    pos += 1;
                }
                continue;
            }
            if pos + 1 < bytes.len() && bytes[pos] == b'/' && bytes[pos + 1] == b'*' {
                pos += 2;
                let mut depth = 1u32;
                while pos < bytes.len() && depth > 0 {
                    if pos + 1 < bytes.len() && bytes[pos] == b'/' && bytes[pos + 1] == b'*' {
                        depth += 1;
                        pos += 2;
                    } else if pos + 1 < bytes.len() && bytes[pos] == b'*' && bytes[pos + 1] == b'/'
                    {
                        depth -= 1;
                        pos += 2;
                    } else {
                        pos += 1;
                    }
                }
                continue;
            }
            break;
        }

        let rest = &authored[pos..];
        let kw_len = if rest.starts_with("enable") {
            6
        } else if rest.starts_with("requires") {
            8
        } else if rest.starts_with("diagnostic") {
            10
        } else {
            break;
        };
        let next_byte = rest.as_bytes().get(kw_len).copied();
        if next_byte.is_none_or(|b| b.is_ascii_alphanumeric() || b == b'_') {
            break;
        }

        // Advance to terminating `;` outside comments and nested parens.
        let mut scan = pos + kw_len;
        let mut paren_depth = 0u32;
        let mut found_semi = None;
        while scan < bytes.len() {
            if scan + 1 < bytes.len() && bytes[scan] == b'/' && bytes[scan + 1] == b'/' {
                while scan < bytes.len() && bytes[scan] != b'\n' {
                    scan += 1;
                }
                continue;
            }
            if scan + 1 < bytes.len() && bytes[scan] == b'/' && bytes[scan + 1] == b'*' {
                scan += 2;
                let mut depth = 1u32;
                while scan < bytes.len() && depth > 0 {
                    if scan + 1 < bytes.len() && bytes[scan] == b'/' && bytes[scan + 1] == b'*' {
                        depth += 1;
                        scan += 2;
                    } else if scan + 1 < bytes.len()
                        && bytes[scan] == b'*'
                        && bytes[scan + 1] == b'/'
                    {
                        depth -= 1;
                        scan += 2;
                    } else {
                        scan += 1;
                    }
                }
                continue;
            }
            match bytes[scan] {
                b'(' => paren_depth += 1,
                b')' => paren_depth = paren_depth.saturating_sub(1),
                b';' if paren_depth == 0 => {
                    found_semi = Some(scan + 1);
                    break;
                }
                _ => {}
            }
            scan += 1;
        }
        let Some(end) = found_semi else {
            break;
        };
        pos = end;
        directive_end = end;
    }

    (&authored[..directive_end], &authored[directive_end..])
}

fn is_valid_wgsl_ident(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Extract the `<name>` from a `fn <name>(` declaration in a comment-free line.
fn extract_fn_decl_name(code_line: &str) -> Option<&str> {
    let mut rest = code_line;
    while let Some(pos) = rest.find("fn") {
        let before_ok = pos == 0
            || !(rest.as_bytes()[pos - 1].is_ascii_alphanumeric()
                || rest.as_bytes()[pos - 1] == b'_');
        let after_kw = &rest[pos + 2..];
        rest = after_kw;
        if !before_ok {
            continue;
        }
        let Some(first) = after_kw.bytes().next() else {
            break;
        };
        if !first.is_ascii_whitespace() {
            continue;
        }
        let trimmed = after_kw.trim_start();
        let ident_len = trimmed
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        if ident_len == 0 {
            continue;
        }
        let name = &trimmed[..ident_len];
        if trimmed[ident_len..].trim_start().starts_with('(') {
            return Some(name);
        }
    }
    None
}

fn line_has_fragment_attr(code_line: &str) -> bool {
    let compact: String = code_line.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    compact.contains("@fragment")
}

/// Strip `/* ... */` block comments and trailing `//` comments from a single line,
/// updating `block_depth` across lines. Returns `(code_without_comments, doc_comment_if_any)`.
fn scan_line_for_pass_parser<'a>(
    line: &'a str,
    block_depth: &mut u32,
) -> (String, Option<&'a str>) {
    let bytes = line.as_bytes();
    let mut code = String::with_capacity(line.len());
    let mut doc: Option<&'a str> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        if *block_depth > 0 {
            if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                *block_depth += 1;
                i += 2;
            } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *block_depth -= 1;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            if code.trim().is_empty() && i + 2 < bytes.len() && bytes[i + 2] == b'/' {
                doc = Some(&line[i + 3..]);
            }
            break;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            *block_depth = 1;
            i += 2;
            continue;
        }
        let ch = line[i..].chars().next().unwrap_or('\0');
        code.push(ch);
        i += ch.len_utf8();
    }
    (code, doc)
}

/// Fast structural probe returning `true` when `source` declares at least one
/// `/// @pass ...` directive outside comments and `struct Inputs`.
pub(crate) fn has_pass_directives(source: &str) -> bool {
    let mut block_depth = 0u32;
    let mut in_inputs = false;
    let mut inputs_brace_depth = 0i32;
    for line in source.lines() {
        let (code, doc) = scan_line_for_pass_parser(line, &mut block_depth);
        let code_trimmed = code.trim();
        if !in_inputs {
            if let Some(doc_text) = doc {
                let d = doc_text.trim_start();
                if let Some(after) = d.strip_prefix("@pass")
                    && after.bytes().next().is_none_or(|b| b.is_ascii_whitespace())
                {
                    return true;
                }
            }
            if has_struct_named(code_trimmed, "Inputs") {
                in_inputs = true;
                for ch in code_trimmed.chars() {
                    if ch == '{' {
                        inputs_brace_depth += 1;
                    } else if ch == '}' {
                        inputs_brace_depth -= 1;
                    }
                }
                if inputs_brace_depth <= 0 && code_trimmed.contains('}') {
                    in_inputs = false;
                    inputs_brace_depth = 0;
                }
            }
        } else {
            for ch in code_trimmed.chars() {
                if ch == '{' {
                    inputs_brace_depth += 1;
                } else if ch == '}' {
                    inputs_brace_depth -= 1;
                }
            }
            if inputs_brace_depth <= 0 && code_trimmed.contains('}') {
                in_inputs = false;
                inputs_brace_depth = 0;
            }
        }
    }
    false
}

/// Parse declarative multi-pass `/// @pass <name> [scale=<f32>] [reads=<a,b>]`
/// directives immediately preceding `@fragment fn <entry_point>(...)` declarations.
pub(crate) fn parse_pass_directives(
    source: &str,
) -> Result<Vec<ShaderPassSpec>, ShaderAssemblyError> {
    struct PendingPass {
        name: String,
        scale: f32,
        reads: Vec<String>,
        saw_fragment: bool,
        header_buf: String,
    }

    let mut passes = Vec::new();
    let mut pending: Option<PendingPass> = None;
    let mut block_depth = 0u32;
    let mut in_inputs = false;
    let mut inputs_brace_depth = 0i32;

    for line in source.lines() {
        let (code, doc) = scan_line_for_pass_parser(line, &mut block_depth);
        let code_trimmed = code.trim();

        if in_inputs {
            for ch in code_trimmed.chars() {
                if ch == '{' {
                    inputs_brace_depth += 1;
                } else if ch == '}' {
                    inputs_brace_depth -= 1;
                }
            }
            if inputs_brace_depth <= 0 && code_trimmed.contains('}') {
                in_inputs = false;
                inputs_brace_depth = 0;
            }
            continue;
        }

        if let Some(doc_text) = doc {
            let d = doc_text.trim_start();
            if let Some(after) = d.strip_prefix("@pass")
                && after.bytes().next().is_none_or(|b| b.is_ascii_whitespace())
            {
                if let Some(prev) = pending.take() {
                    return Err(ShaderAssemblyError(format!(
                        "@pass '{}' must be immediately followed by a '@fragment fn' entry point",
                        prev.name
                    )));
                }
                let mut tokens = after.split_whitespace();
                let Some(name) = tokens.next() else {
                    return Err(ShaderAssemblyError(
                        "@pass directive is missing a pass name (expected '/// @pass <name> [scale=<f32>] [reads=<a,b>]')".into(),
                    ));
                };
                if !is_valid_wgsl_ident(name) {
                    return Err(ShaderAssemblyError(format!(
                        "@pass name '{name}' is not a valid WGSL identifier"
                    )));
                }
                if name == "nux" || name.starts_with("nux_") {
                    return Err(ShaderAssemblyError(format!(
                        "@pass name '{name}' uses reserved engine identifier or 'nux_' prefix"
                    )));
                }

                let mut scale = 1.0f32;
                let mut saw_scale = false;
                let mut reads = Vec::new();
                let mut saw_reads = false;
                for tok in tokens {
                    if let Some(raw_scale) = tok.strip_prefix("scale=") {
                        if saw_scale {
                            return Err(ShaderAssemblyError(format!(
                                "@pass '{name}' specifies 'scale=' more than once"
                            )));
                        }
                        saw_scale = true;
                        let parsed: f32 = raw_scale.parse().map_err(|_| {
                            ShaderAssemblyError(format!(
                                "@pass '{name}' has invalid scale '{raw_scale}'"
                            ))
                        })?;
                        if !parsed.is_finite() || parsed <= 0.0 || parsed > 2.0 {
                            return Err(ShaderAssemblyError(format!(
                                "@pass '{name}' has invalid scale {parsed} (expected finite value in (0.0, 2.0])"
                            )));
                        }
                        scale = parsed;
                    } else if let Some(raw_reads) = tok.strip_prefix("reads=") {
                        if saw_reads {
                            return Err(ShaderAssemblyError(format!(
                                "@pass '{name}' specifies 'reads=' more than once"
                            )));
                        }
                        saw_reads = true;
                        if raw_reads.is_empty() {
                            return Err(ShaderAssemblyError(format!(
                                "@pass '{name}' has an empty 'reads=' list"
                            )));
                        }
                        let mut seen_reads = BTreeSet::new();
                        for part in raw_reads.split(',') {
                            let target = part.trim();
                            let valid_target = if let Some(base) = parse_pass_prev_read(target) {
                                !base.is_empty()
                                    && is_valid_wgsl_ident(base)
                                    && base != NUX_PASS_INPUT_LAYER
                                    && base != NUX_PASS_INPUT_PREV
                                    && base != "nux"
                                    && !base.starts_with("nux_")
                            } else {
                                !target.is_empty() && is_valid_wgsl_ident(target)
                            };
                            if !valid_target {
                                return Err(ShaderAssemblyError(format!(
                                    "@pass '{name}' has invalid read target '{part}' in 'reads={raw_reads}'"
                                )));
                            }
                            if !seen_reads.insert(target.to_owned()) {
                                return Err(ShaderAssemblyError(format!(
                                    "@pass '{name}' lists duplicate read target '{target}'"
                                )));
                            }
                            reads.push(target.to_owned());
                        }
                        if reads.len() > MAX_NXIF_PASS_READS {
                            return Err(ShaderAssemblyError(format!(
                                "@pass '{name}' declares {} reads, exceeding limit of {MAX_NXIF_PASS_READS}",
                                reads.len()
                            )));
                        }
                    } else {
                        return Err(ShaderAssemblyError(format!(
                            "unknown @pass option '{tok}' on pass '{name}' (expected 'scale=<f32>' or 'reads=<a,b>')"
                        )));
                    }
                }
                pending = Some(PendingPass {
                    name: name.to_owned(),
                    scale,
                    reads,
                    saw_fragment: false,
                    header_buf: String::new(),
                });
            }
            continue;
        }

        if code_trimmed.is_empty() {
            continue;
        }

        if let Some(active) = pending.as_mut() {
            if !active.header_buf.is_empty() {
                active.header_buf.push(' ');
            }
            active.header_buf.push_str(code_trimmed);
            if line_has_fragment_attr(&active.header_buf) {
                active.saw_fragment = true;
            }
            if let Some(entry_name) = extract_fn_decl_name(&active.header_buf) {
                if !active.saw_fragment {
                    let pname = active.name.clone();
                    return Err(ShaderAssemblyError(format!(
                        "@pass '{pname}' must precede a '@fragment fn' entry point (found 'fn {entry_name}' without '@fragment')"
                    )));
                }
                let entry_owned = entry_name.to_owned();
                let finished = pending.take().expect("active pending pass");
                passes.push(ShaderPassSpec {
                    name: finished.name,
                    scale: finished.scale,
                    entry_point: entry_owned,
                    reads: finished.reads,
                });
                continue;
            }
            // Allow multi-line attribute lists and multi-line `fn <ident>\n(` headers
            // before rejecting unrelated declarations.
            let stripped_attrs = strip_leading_wgsl_attributes(&active.header_buf).trim();
            let valid_partial_header = !active.header_buf.contains(';')
                && !active.header_buf.contains('{')
                && (stripped_attrs.is_empty()
                    || stripped_attrs == "fn"
                    || stripped_attrs
                        .strip_prefix("fn")
                        .is_some_and(|rest| {
                            rest.bytes().next().is_some_and(|b| b.is_ascii_whitespace())
                                && is_valid_wgsl_ident(rest.trim())
                        }));
            if valid_partial_header {
                continue;
            }
            let pname = active.name.clone();
            return Err(ShaderAssemblyError(format!(
                "@pass '{pname}' must be immediately followed by a '@fragment fn' entry point"
            )));
        }

        if has_struct_named(code_trimmed, "Inputs") {
            in_inputs = true;
            for ch in code_trimmed.chars() {
                if ch == '{' {
                    inputs_brace_depth += 1;
                } else if ch == '}' {
                    inputs_brace_depth -= 1;
                }
            }
            if inputs_brace_depth <= 0 && code_trimmed.contains('}') {
                in_inputs = false;
                inputs_brace_depth = 0;
            }
        }
    }

    if let Some(dangling) = pending {
        return Err(ShaderAssemblyError(format!(
            "@pass '{}' at end of file is not followed by a '@fragment fn' entry point",
            dangling.name
        )));
    }

    if !passes.is_empty() {
        validate_multipass_dag(&passes)?;
    }

    Ok(passes)
}

/// Fast structural probe returning `true` when `source` declares a
/// `/// @hook material3d` directive outside comments and `struct Inputs`.
pub(crate) fn has_material3d_hook_directive(source: &str) -> bool {
    let mut block_depth = 0u32;
    let mut in_inputs = false;
    let mut inputs_brace_depth = 0i32;
    for line in source.lines() {
        let (code, doc) = scan_line_for_pass_parser(line, &mut block_depth);
        let code_trimmed = code.trim();
        if !in_inputs {
            if let Some(doc_text) = doc {
                let d = doc_text.trim_start();
                if let Some(after) = d.strip_prefix("@hook")
                    && after.bytes().next().is_some_and(|b| b.is_ascii_whitespace())
                    && after.split_whitespace().next() == Some("material3d")
                {
                    return true;
                }
            }
            if has_struct_named(code_trimmed, "Inputs") {
                in_inputs = true;
                for ch in code_trimmed.chars() {
                    if ch == '{' {
                        inputs_brace_depth += 1;
                    } else if ch == '}' {
                        inputs_brace_depth -= 1;
                    }
                }
                if inputs_brace_depth <= 0 && code_trimmed.contains('}') {
                    in_inputs = false;
                    inputs_brace_depth = 0;
                }
            }
        } else {
            for ch in code_trimmed.chars() {
                if ch == '{' {
                    inputs_brace_depth += 1;
                } else if ch == '}' {
                    inputs_brace_depth -= 1;
                }
            }
            if inputs_brace_depth <= 0 && code_trimmed.contains('}') {
                in_inputs = false;
                inputs_brace_depth = 0;
            }
        }
    }
    false
}

/// Parse an optional `/// @hook material3d [alpha=opaque|mask|blend|add] [double_sided] [unlit]`
/// directive outside block comments and `struct Inputs`.
pub(crate) fn parse_material3d_hook_directive(
    source: &str,
) -> Result<ParsedMaterial3dDirective, ShaderAssemblyError> {
    let mut parsed = ParsedMaterial3dDirective::default();
    let mut saw_alpha = false;
    let mut block_depth = 0u32;
    let mut in_inputs = false;
    let mut inputs_brace_depth = 0i32;

    for line in source.lines() {
        let (code, doc) = scan_line_for_pass_parser(line, &mut block_depth);
        let code_trimmed = code.trim();

        if in_inputs {
            for ch in code_trimmed.chars() {
                if ch == '{' {
                    inputs_brace_depth += 1;
                } else if ch == '}' {
                    inputs_brace_depth -= 1;
                }
            }
            if inputs_brace_depth <= 0 && code_trimmed.contains('}') {
                in_inputs = false;
                inputs_brace_depth = 0;
            }
            continue;
        }

        if let Some(doc_text) = doc {
            let d = doc_text.trim_start();
            if let Some(after) = d.strip_prefix("@hook")
                && after.bytes().next().is_none_or(|b| b.is_ascii_whitespace())
            {
                if parsed.saw_directive {
                    return Err(ShaderAssemblyError(
                        "duplicate '/// @hook' directive in material3d WGSL".into(),
                    ));
                }
                let mut tokens = after.split_whitespace();
                let Some(kind) = tokens.next() else {
                    return Err(ShaderAssemblyError(
                        "@hook directive is missing hook kind (expected '/// @hook material3d')".into(),
                    ));
                };
                if kind != "material3d" {
                    return Err(ShaderAssemblyError(format!(
                        "@hook directive specifies '{kind}', expected 'material3d'"
                    )));
                }
                parsed.saw_directive = true;
                for tok in tokens {
                    if let Some(alpha) = tok.strip_prefix("alpha=") {
                        if saw_alpha {
                            return Err(ShaderAssemblyError(
                                "@hook material3d specifies 'alpha=' more than once".into(),
                            ));
                        }
                        saw_alpha = true;
                        parsed.alpha_mode = match alpha {
                            "opaque" => 0,
                            "mask" => 1,
                            "blend" => 2,
                            "add" => 3,
                            other => {
                                return Err(ShaderAssemblyError(format!(
                                    "unknown @hook material3d alpha mode '{other}' (expected 'opaque', 'mask', 'blend', or 'add')"
                                )));
                            }
                        };
                    } else if tok == "double_sided" || tok == "double-sided" {
                        parsed.double_sided = true;
                    } else if tok == "unlit" {
                        parsed.unlit = true;
                    } else {
                        return Err(ShaderAssemblyError(format!(
                            "unknown @hook material3d option '{tok}' (expected 'alpha=opaque|mask|blend|add', 'double_sided', or 'unlit')"
                        )));
                    }
                }
            }
            continue;
        }

        if has_struct_named(code_trimmed, "Inputs") {
            in_inputs = true;
            for ch in code_trimmed.chars() {
                if ch == '{' {
                    inputs_brace_depth += 1;
                } else if ch == '}' {
                    inputs_brace_depth -= 1;
                }
            }
            if inputs_brace_depth <= 0 && code_trimmed.contains('}') {
                in_inputs = false;
                inputs_brace_depth = 0;
            }
        }
    }

    Ok(parsed)
}

/// Assemble a complete, validatable WGSL module from an authored Primer hook shader.
/// Rewrites every `textureSample*(nux_layer, ...)` call in `authored_body` so
/// its UV coordinate maps through `_nux_layer_uv(...)` (and gradients through
/// `_nux_layer_grad(...)`).
///
/// Returns `None` (leaving the authored body untouched) if:
/// - `authored_body` does not sample `nux_layer`,
/// - `authored_body` references `_nux_layer_uv` / `_nux_layer_grad`,
/// - ANY non-comment occurrence of `nux_layer` appears outside a supported
///   3/4/5-arg `textureSample`/`textureSampleLevel`/`textureSampleBias`/`textureSampleGrad`
///   call without a texel offset argument (e.g. `textureLoad`, `textureDimensions`,
///   `textureGather`, helper argument, or 4-arg texel offset).
fn rewrite_layer_subrect_samples(authored_body: &str) -> Option<String> {
    let stripped = strip_wgsl_comments(authored_body);
    if !contains_ident(&stripped, "nux_layer")
        || contains_ident(&stripped, "_nux_layer_uv")
        || contains_ident(&stripped, "_nux_layer_grad")
    {
        return None;
    }
    // Bail out if the shader defines a user function shadowing any WGSL texture
    // sampling built-in so we never rewrite user helper calls.
    for line in stripped.lines() {
        if matches!(
            extract_fn_decl_name(line),
            Some("textureSample" | "textureSampleLevel" | "textureSampleBias" | "textureSampleGrad")
        ) {
            return None;
        }
    }

    let bytes = authored_body.as_bytes();
    let len = bytes.len();
    let is_id = |b: u8| b.is_ascii_alphanumeric() || b == b'_';

    let skip_ws_and_comments = |mut pos: usize| -> usize {
        while pos < len {
            if bytes[pos].is_ascii_whitespace() {
                pos += 1;
            } else if pos + 1 < len && bytes[pos] == b'/' && bytes[pos + 1] == b'/' {
                pos += 2;
                while pos < len && bytes[pos] != b'\n' && bytes[pos] != b'\r' {
                    pos += 1;
                }
            } else if pos + 1 < len && bytes[pos] == b'/' && bytes[pos + 1] == b'*' {
                pos += 2;
                let mut depth = 1u32;
                while pos < len && depth > 0 {
                    if pos + 1 < len && bytes[pos] == b'/' && bytes[pos + 1] == b'*' {
                        depth += 1;
                        pos += 2;
                    } else if pos + 1 < len && bytes[pos] == b'*' && bytes[pos + 1] == b'/' {
                        depth -= 1;
                        pos += 2;
                    } else {
                        pos += 1;
                    }
                }
            } else {
                break;
            }
        }
        pos
    };

    // Parses balanced `(...)` starting at `open_paren` (which must be `b'('`),
    // returning `(arg_ranges, close_paren)` for top-level comma-separated args.
    let parse_call_args = |open_paren: usize| -> Option<(Vec<(usize, usize)>, usize)> {
        if open_paren >= len || bytes[open_paren] != b'(' {
            return None;
        }
        let mut args = Vec::new();
        let mut pos = open_paren + 1;
        let mut arg_start = pos;
        let mut paren = 0u32;
        let mut bracket = 0u32;
        let mut brace = 0u32;
        while pos < len {
            if pos + 1 < len && bytes[pos] == b'/' && bytes[pos + 1] == b'/' {
                pos += 2;
                while pos < len && bytes[pos] != b'\n' && bytes[pos] != b'\r' {
                    pos += 1;
                }
                continue;
            }
            if pos + 1 < len && bytes[pos] == b'/' && bytes[pos + 1] == b'*' {
                pos += 2;
                let mut depth = 1u32;
                while pos < len && depth > 0 {
                    if pos + 1 < len && bytes[pos] == b'/' && bytes[pos + 1] == b'*' {
                        depth += 1;
                        pos += 2;
                    } else if pos + 1 < len && bytes[pos] == b'*' && bytes[pos + 1] == b'/' {
                        depth -= 1;
                        pos += 2;
                    } else {
                        pos += 1;
                    }
                }
                continue;
            }
            match bytes[pos] {
                b'(' => paren += 1,
                b')' => {
                    if paren == 0 && bracket == 0 && brace == 0 {
                        let tail = authored_body[arg_start..pos].trim();
                        if !tail.is_empty() {
                            args.push((arg_start, pos));
                        }
                        return Some((args, pos));
                    }
                    paren = paren.checked_sub(1)?;
                }
                b'[' => bracket += 1,
                b']' => bracket = bracket.checked_sub(1)?,
                b'{' => brace += 1,
                b'}' => brace = brace.checked_sub(1)?,
                b',' if paren == 0 && bracket == 0 && brace == 0 => {
                    args.push((arg_start, pos));
                    arg_start = pos + 1;
                }
                _ => {}
            }
            pos += 1;
        }
        None
    };

    let mut out = String::with_capacity(authored_body.len() + 128);
    let mut i = 0usize;
    let mut copied_up_to = 0usize;
    let mut rewrote_any = false;

    while i < len {
        // Skip comments verbatim.
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
            continue;
        }
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            let mut depth = 1u32;
            while i < len && depth > 0 {
                if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }

        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let ident_start = i;
            i += 1;
            while i < len && is_id(bytes[i]) {
                i += 1;
            }
            let ident = &authored_body[ident_start..i];
            if ident == "nux_layer" {
                // Unmatched `nux_layer` reference outside a supported `textureSample*` call.
                return None;
            }
            let expected_args = match ident {
                "textureSample" => Some((3usize, false)),
                "textureSampleLevel" | "textureSampleBias" => Some((4usize, false)),
                "textureSampleGrad" => Some((5usize, true)),
                _ => None,
            };
            if let Some((req_argc, is_grad)) = expected_args {
                let open = skip_ws_and_comments(i);
                if open < len && bytes[open] == b'(' {
                    let (args, close) = parse_call_args(open)?;
                    if let Some(&(a0_s, a0_e)) = args.first()
                        && strip_wgsl_comments(&authored_body[a0_s..a0_e]).trim() == "nux_layer"
                    {
                        if args.len() != req_argc {
                            // E.g. 4-arg `textureSample` with constant texel offset -> bail out.
                            return None;
                        }
                        for &(as_, ae) in &args[1..] {
                            if contains_ident(
                                &strip_wgsl_comments(&authored_body[as_..ae]),
                                "nux_layer",
                            ) {
                                return None;
                            }
                        }
                        let (c_s, c_e) = args[2];
                        let coord_src = &authored_body[c_s..c_e];
                        if !is_grad {
                            out.push_str(&authored_body[copied_up_to..c_s]);
                            out.push_str("_nux_layer_uv(");
                            out.push_str(coord_src);
                            out.push(')');
                            out.push_str(&authored_body[c_e..=close]);
                        } else {
                            let (gx_s, gx_e) = args[3];
                            let (gy_s, gy_e) = args[4];
                            out.push_str(&authored_body[copied_up_to..c_s]);
                            out.push_str("_nux_layer_uv(");
                            out.push_str(coord_src);
                            out.push(')');
                            out.push_str(&authored_body[c_e..gx_s]);
                            out.push_str("_nux_layer_grad(");
                            out.push_str(&authored_body[gx_s..gx_e]);
                            out.push(')');
                            out.push_str(&authored_body[gx_e..gy_s]);
                            out.push_str("_nux_layer_grad(");
                            out.push_str(&authored_body[gy_s..gy_e]);
                            out.push(')');
                            out.push_str(&authored_body[gy_e..=close]);
                        }
                        copied_up_to = close + 1;
                        i = close + 1;
                        rewrote_any = true;
                        continue;
                    }
                }
            }
            continue;
        }
        i += 1;
    }

    if !rewrote_any {
        return None;
    }
    out.push_str(&authored_body[copied_up_to..]);
    Some(out)
}

pub(crate) fn prepare_hook_wgsl(
    authored: &str,
    hook: ShaderHookKind,
    geometry: ShaderGeometryKind,
) -> Result<PreparedHookWgsl, ShaderAssemblyError> {
    prepare_hook_wgsl_with_layer_subrect(authored, hook, geometry, true)
}

pub(crate) fn prepare_hook_wgsl_without_layer_subrect(
    authored: &str,
    hook: ShaderHookKind,
    geometry: ShaderGeometryKind,
) -> Result<PreparedHookWgsl, ShaderAssemblyError> {
    prepare_hook_wgsl_with_layer_subrect(authored, hook, geometry, false)
}

fn prepare_hook_wgsl_with_layer_subrect(
    authored: &str,
    hook: ShaderHookKind,
    geometry: ShaderGeometryKind,
    enable_layer_subrect: bool,
) -> Result<PreparedHookWgsl, ShaderAssemblyError> {
    let code = strip_wgsl_comments(authored);

    if hook == ShaderHookKind::Material3d {
        return prepare_material3d_hook_wgsl(authored, &code);
    }

    // Reject authors trying to redefine engine-owned Group 0 structs.
    if has_struct_named(&code, "NuxFrame") || has_struct_named(&code, "NuxVert") {
        return Err(ShaderAssemblyError(
            "authored hook WGSL must not redeclare reserved engine structs 'NuxFrame' or 'NuxVert'"
                .into(),
        ));
    }
    if hook == ShaderHookKind::Paint
        && (has_struct_named(&code, "NuxPaint") || has_struct_named(&code, "NuxPaintMeta"))
    {
        return Err(ShaderAssemblyError(
            "authored paint WGSL must not redeclare reserved 'NuxPaint' or 'NuxPaintMeta'".into(),
        ));
    }

    let passes = parse_pass_directives(authored)?;
    if hook == ShaderHookKind::Paint && !passes.is_empty() {
        return Err(ShaderAssemblyError(
            "shader-paint WGSL does not support multi-pass '@pass' directives".into(),
        ));
    }
    if hook == ShaderHookKind::Paint && (has_vertex_entry(&code) || has_fragment_entry(&code)) {
        return Err(ShaderAssemblyError(
            "shader-paint WGSL implements 'fn paint(c: NuxPaint) -> vec4<f32>' and must not declare @vertex or @fragment"
                .into(),
        ));
    }
    if hook == ShaderHookKind::Paint && !contains_ident(&code, "paint") {
        return Err(ShaderAssemblyError(
            "shader-paint WGSL must declare 'fn paint(c: NuxPaint) -> vec4<f32>'".into(),
        ));
    }
    if hook != ShaderHookKind::Paint && !has_fragment_entry(&code) {
        return Err(ShaderAssemblyError(
            "shader WGSL must declare a '@fragment fn fs_main(...)' entry point".into(),
        ));
    }
    if geometry == ShaderGeometryKind::Custom && !has_vertex_entry(&code) {
        return Err(ShaderAssemblyError(
            "custom geometry shader requires an authored '@vertex fn vs_main(...)' entry point"
                .into(),
        ));
    }

    let has_inputs = has_struct_inputs(&code);
    let annotations = if has_inputs {
        parse_inputs_annotations(authored)?
    } else {
        BTreeMap::new()
    };

    let uses_nux_ident = hook == ShaderHookKind::Paint || contains_ident(&code, "nux");
    let uses_layer_ident = contains_ident(&code, "nux_layer")
        || passes
            .iter()
            .any(|p| p.reads.iter().any(|r| r == NUX_PASS_INPUT_LAYER));
    let uses_prev_ident = contains_ident(&code, "nux_prev")
        || passes
            .iter()
            .any(|p| p.reads.iter().any(|r| r == NUX_PASS_INPUT_PREV));
    let group1_textures = find_group1_textures(&code);

    if passes.is_empty() && hook == ShaderHookKind::LayerEffect && uses_prev_ident {
        return Err(ShaderAssemblyError(
            "shader-effect cannot reference 'nux_prev' alongside 'nux_layer' in single-pass mode"
                .into(),
        ));
    }
    if hook != ShaderHookKind::LayerEffect && uses_layer_ident {
        return Err(ShaderAssemblyError(
            "'nux_layer' is only available in shader-effect hooks".into(),
        ));
    }

    // Collect named pass outputs (same-frame `<pass>` and temporal `<pass>.prev` -> `<pass>_prev`)
    // that are read by at least one pass, in pass declaration order.
    let mut multipass_read_textures: Vec<String> = Vec::new();
    if !passes.is_empty() {
        for pass in &passes {
            let is_read_same_frame = passes
                .iter()
                .any(|consumer| consumer.reads.iter().any(|r| r == &pass.name));
            if is_read_same_frame {
                if group1_textures.iter().any(|(_, name)| name == &pass.name) {
                    return Err(ShaderAssemblyError(format!(
                        "@pass '{}' collides with Group 1 texture '{}'",
                        pass.name, pass.name
                    )));
                }
                multipass_read_textures.push(pass.name.clone());
            }
            let prev_token = format!("{}{NUX_PASS_PREV_SUFFIX}", pass.name);
            let is_read_prev = passes
                .iter()
                .any(|consumer| consumer.reads.iter().any(|r| r == &prev_token));
            if is_read_prev {
                let prev_var = format!("{}_prev", pass.name);
                if passes.iter().any(|other| other.name == prev_var) {
                    return Err(ShaderAssemblyError(format!(
                        "@pass '{}' temporal feedback variable '{prev_var}' collides with @pass '{prev_var}'",
                        pass.name
                    )));
                }
                if group1_textures.iter().any(|(_, name)| name == &prev_var) {
                    return Err(ShaderAssemblyError(format!(
                        "@pass '{}' temporal feedback variable '{prev_var}' collides with Group 1 texture '{prev_var}'",
                        pass.name
                    )));
                }
                multipass_read_textures.push(prev_var);
            }
        }
    }

    let (directives, authored_body) = split_leading_wgsl_directives(authored);
    let compact_code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let has_authored_g0_b0 = compact_code.contains("@group(0)@binding(0)")
        || compact_code.contains("@binding(0)@group(0)")
        || compact_code.contains("@group(0u)@binding(0u)")
        || compact_code.contains("@binding(0u)@group(0u)");
    let rewritten_body = if enable_layer_subrect
        && hook == ShaderHookKind::LayerEffect
        && uses_layer_ident
        && !has_authored_g0_b0
    {
        rewrite_layer_subrect_samples(authored_body)
    } else {
        None
    };
    let rewrote_layer_subrect = rewritten_body.is_some();
    let effective_authored_body = rewritten_body.as_deref().unwrap_or(authored_body);

    let frame_prelude = if rewrote_layer_subrect {
        GROUP0_FRAME_STRUCT_LAYER_SUBRECT_PRELUDE
    } else {
        GROUP0_FRAME_STRUCT_PRELUDE
    };
    let mut out = String::with_capacity(
        effective_authored_body.len() + frame_prelude.len() + 2048,
    );
    let directive_range_in_expanded = 0..directives.len();
    if !directives.is_empty() {
        out.push_str(directives);
        if !directives.ends_with('\n') {
            out.push('\n');
        }
    }
    out.push_str(frame_prelude);
    if uses_nux_ident || rewrote_layer_subrect {
        out.push_str(GROUP0_FRAME_BINDING);
    }
    if rewrote_layer_subrect {
        out.push_str(GROUP0_LAYER_SUBRECT_HELPERS);
    }

    if passes.is_empty() {
        match hook {
            ShaderHookKind::LayerEffect => {
                if uses_layer_ident {
                    out.push_str(GROUP0_LAYER_BINDINGS);
                }
            }
            ShaderHookKind::Surface | ShaderHookKind::Paint | ShaderHookKind::Material3d => {
                if uses_prev_ident {
                    out.push_str(GROUP0_PREV_BINDINGS);
                }
            }
        }
    } else {
        // Multi-pass Group 0 layout:
        //   0: nux: NuxFrame (emitted above if referenced)
        //   1..=2: primary built-in texture (`nux_layer` or `nux_prev`) + its sampler
        //   3: reserved for `nux_paint_meta`
        //   4+: secondary built-in (`nux_prev` when `nux_layer` is also used) and named `@pass` textures + paired `<name>_sampler`s.
        let mut next_g0_binding = 4u32;
        let alloc_g0 = |next: &mut u32| -> Result<u32, ShaderAssemblyError> {
            let b = *next;
            if b > u32::from(u8::MAX) {
                return Err(ShaderAssemblyError(
                    "multi-pass Group 0 texture/sampler bindings exceed RSTB u8 limit".into(),
                ));
            }
            *next += 1;
            Ok(b)
        };

        if uses_layer_ident {
            out.push_str("@group(0) @binding(1) var nux_layer: texture_2d<f32>;\n");
            let uses_nux_sampler = contains_ident(&code, "nux_sampler");
            let uses_layer_sampler = contains_ident(&code, "nux_layer_sampler");
            if uses_nux_sampler {
                out.push_str("@group(0) @binding(2) var nux_sampler: sampler;\n");
                if uses_layer_sampler {
                    let b = alloc_g0(&mut next_g0_binding)?;
                    out.push_str(&format!(
                        "@group(0) @binding({b}) var nux_layer_sampler: sampler;\n"
                    ));
                }
            } else if uses_layer_sampler {
                out.push_str("@group(0) @binding(2) var nux_layer_sampler: sampler;\n");
            }
            if uses_prev_ident {
                let tb = alloc_g0(&mut next_g0_binding)?;
                out.push_str(&format!(
                    "@group(0) @binding({tb}) var nux_prev: texture_2d<f32>;\n"
                ));
                if contains_ident(&code, "nux_prev_sampler") {
                    let sb = alloc_g0(&mut next_g0_binding)?;
                    out.push_str(&format!(
                        "@group(0) @binding({sb}) var nux_prev_sampler: sampler;\n"
                    ));
                }
            }
        } else if uses_prev_ident {
            out.push_str("@group(0) @binding(1) var nux_prev: texture_2d<f32>;\n");
            let uses_prev_sampler = contains_ident(&code, "nux_prev_sampler");
            let uses_nux_sampler = contains_ident(&code, "nux_sampler");
            if uses_prev_sampler {
                out.push_str("@group(0) @binding(2) var nux_prev_sampler: sampler;\n");
                if uses_nux_sampler {
                    let b = alloc_g0(&mut next_g0_binding)?;
                    out.push_str(&format!(
                        "@group(0) @binding({b}) var nux_sampler: sampler;\n"
                    ));
                }
            } else if uses_nux_sampler {
                out.push_str("@group(0) @binding(2) var nux_sampler: sampler;\n");
            }
        }

        for pass_name in &multipass_read_textures {
            let tb = alloc_g0(&mut next_g0_binding)?;
            out.push_str(&format!(
                "@group(0) @binding({tb}) var {pass_name}: texture_2d<f32>;\n"
            ));
            let sampler_name = format!("{pass_name}_sampler");
            if !has_explicit_sampler(&code, &sampler_name) && contains_ident(&code, &sampler_name) {
                let sb = alloc_g0(&mut next_g0_binding)?;
                out.push_str(&format!(
                    "@group(0) @binding({sb}) var {sampler_name}: sampler;\n"
                ));
            }
        }
    }

    append_used_procedurals_prelude(&mut out, &code);

    if hook == ShaderHookKind::Paint {
        out.push_str(PAINT_PRELUDE);
    } else if !has_vertex_entry(&code) {
        match geometry {
            ShaderGeometryKind::Quad => out.push_str(QUAD_AUTO_VERTEX),
            ShaderGeometryKind::Grid => out.push_str(GRID_AUTO_VERTEX),
            ShaderGeometryKind::Custom => unreachable!("checked above"),
        }
    }

    // For non-Quad multi-pass shaders (e.g. Custom 3D mesh + depth pass followed by a
    // fullscreen post-process pass), refuse naming a downstream pass `main` (which would
    // collide with `vs_main` in `select_pass_vertex_entry`), and inject `vs_quad` automatically
    // when any upstream-reading pass lacks a dedicated fullscreen vertex entry.
    if !passes.is_empty() && geometry != ShaderGeometryKind::Quad {
        if passes
            .iter()
            .any(|p| pass_reads_upstream_pass(p) && p.name == "main")
        {
            return Err(ShaderAssemblyError(
                "post-processing @pass cannot be named 'main' on grid/custom geometry because 'vs_main' is reserved for the primary geometry pass; name the pass e.g. 'composite' or 'output'".into(),
            ));
        }
        let has_shared_quad_vs = has_fn_decl(&code, "vs_quad")
            || has_fn_decl(&code, "vs_fullscreen")
            || has_fn_decl(&code, "vs_pass");
        let needs_quad_vs = !has_shared_quad_vs
            && passes.iter().any(|p| {
                pass_reads_upstream_pass(p) && !has_fn_decl(&code, &format!("vs_{}", p.name))
            });
        if needs_quad_vs {
            out.push_str(QUAD_PASS_AUTO_VERTEX);
        }
    }

    out.push_str("\n// --- Authored Hook WGSL ---\n");
    let body_start = out.len();
    out.push_str(effective_authored_body);
    let body_end = out.len();
    if !effective_authored_body.ends_with('\n') {
        out.push('\n');
    }

    if has_inputs && !has_explicit_input_uniform(&code) {
        out.push_str("\n@group(1) @binding(0) var<uniform> input: Inputs;\n");
    }
    for (tex_binding, tex_name) in &group1_textures {
        let sampler_name = format!("{tex_name}_sampler");
        if !has_explicit_sampler(&code, &sampler_name) && contains_ident(&code, &sampler_name) {
            let sampler_binding = tex_binding + 8;
            out.push_str(&format!(
                "@group(1) @binding({sampler_binding}) var {sampler_name}: sampler;\n"
            ));
        }
    }

    if hook == ShaderHookKind::Paint {
        out.push('\n');
        out.push_str(PAINT_FRAGMENT_WRAPPER);
    }

    Ok(PreparedHookWgsl {
        wgsl: out,
        has_inputs_struct: has_inputs,
        annotations,
        passes,
        material_directive: ParsedMaterial3dDirective::default(),
        directive_range_in_expanded,
        authored_body_in_expanded: body_start..body_end,
        authored_body_offset: directives.len(),
        rewrote_layer_subrect,
    })
}

fn prepare_material3d_hook_wgsl(
    authored: &str,
    code: &str,
) -> Result<PreparedHookWgsl, ShaderAssemblyError> {
    for reserved in [
        "NuxLight3d",
        "NuxScene3d",
        "NuxDeform3d",
        "NuxVert3d",
        "NuxFrag3d",
        "NuxMaterialOut",
        "NuxVertexIn3d",
        "NuxInstanceIn3d",
        "NuxSkinIn3d",
        "NuxVertexOut3d",
    ] {
        if has_struct_named(code, reserved) {
            return Err(ShaderAssemblyError(format!(
                "authored material3d WGSL must not redeclare reserved engine struct '{reserved}'"
            )));
        }
    }

    let passes = parse_pass_directives(authored)?;
    if !passes.is_empty() {
        return Err(ShaderAssemblyError(
            "material3d WGSL does not support multi-pass '@pass' directives".into(),
        ));
    }
    if has_compute_entry(code) {
        return Err(ShaderAssemblyError(
            "material3d WGSL does not support @compute entry points".into(),
        ));
    }
    if has_vertex_entry(code) || has_fragment_entry(code) {
        return Err(ShaderAssemblyError(
            "material3d WGSL implements 'fn fs_material(in: NuxFrag3d) -> NuxMaterialOut' (and optional 'fn vs_material(v: NuxVert3d) -> NuxVert3d') and must not declare @vertex or @fragment"
                .into(),
        ));
    }
    if !has_fn_decl(code, "fs_material") {
        return Err(ShaderAssemblyError(
            "material3d WGSL must declare 'fn fs_material(in: NuxFrag3d) -> NuxMaterialOut'".into(),
        ));
    }
    if contains_ident(code, "nux_layer") {
        return Err(ShaderAssemblyError(
            "'nux_layer' is only available in shader-effect hooks".into(),
        ));
    }
    if contains_ident(code, "nux_prev") {
        return Err(ShaderAssemblyError(
            "'nux_prev' is not available in material3d hooks".into(),
        ));
    }

    let material_directive = parse_material3d_hook_directive(authored)?;
    let has_inputs = has_struct_inputs(code);
    let annotations = if has_inputs {
        parse_inputs_annotations(authored)?
    } else {
        BTreeMap::new()
    };
    let group1_textures = find_group1_textures(code);
    let has_vs_material = has_fn_decl(code, "vs_material");

    let uses_pbr_default = [
        "nux_pbr_default",
        "_nux_base_sample",
        "_nux_mr_sample",
        "_nux_em_sample",
        "_nux_normal_sample",
        "_nux_occ_sample",
        "_nux_dp1",
        "_nux_dp2",
        "_nux_duv1",
        "_nux_duv2",
        "_nux_select_uv",
        "_nux_transform_uv",
        "_nux_pbr_srgb_to_linear",
        "_nux_perturb_normal",
    ]
    .iter()
    .any(|helper| contains_ident(code, helper));
    let uses_lighting_helpers = [
        "_nux_unpack_depth",
        "_nux_sample_shadow",
        "_nux_ggx_distribution",
        "_nux_schlick_fresnel",
        "_nux_smith_g1",
        "_nux_eval_light",
        "_nux_shade_material",
    ]
    .iter()
    .any(|helper| contains_ident(code, helper));
    let statically_unlit = !uses_pbr_default
        && !uses_lighting_helpers
        && contains_ident(code, "nux_unlit")
        && !code_can_produce_lit_material_out(code);

    let (directives, authored_body) = split_leading_wgsl_directives(authored);
    let mut out = String::with_capacity(
        authored.len() + MATERIAL3D_CORE_STRUCTS_PRELUDE.len() + MATERIAL3D_IO_AND_VERTEX_PRELUDE.len() + 4096,
    );
    let directive_range_in_expanded = 0..directives.len();
    if !directives.is_empty() {
        out.push_str(directives);
        if !directives.ends_with('\n') {
            out.push('\n');
        }
    }
    out.push_str(MATERIAL3D_CORE_STRUCTS_PRELUDE);
    for (binding, name, ty) in [
        (1, "nux_base_color_tex", "texture_2d<f32>"),
        (2, "nux_mr_tex", "texture_2d<f32>"),
        (3, "nux_emissive_tex", "texture_2d<f32>"),
        (4, "nux_normal_tex", "texture_2d<f32>"),
        (5, "nux_occlusion_tex", "texture_2d<f32>"),
        (7, "nux_base_color_sampler", "sampler"),
        (8, "nux_mr_sampler", "sampler"),
        (9, "nux_emissive_sampler", "sampler"),
        (10, "nux_normal_sampler", "sampler"),
        (11, "nux_occlusion_sampler", "sampler"),
    ] {
        if uses_pbr_default || contains_ident(code, name) {
            out.push_str(&format!("@group(0) @binding({binding}) var {name}: {ty};\n"));
        }
    }
    for (binding, name, ty) in [
        (6, "nux_shadow_tex", "texture_2d<f32>"),
        (12, "nux_shadow_sampler", "sampler"),
    ] {
        if !statically_unlit || contains_ident(code, name) {
            out.push_str(&format!("@group(0) @binding({binding}) var {name}: {ty};\n"));
        }
    }
    out.push('\n');
    out.push_str(MATERIAL3D_IO_AND_VERTEX_PRELUDE);
    if uses_pbr_default {
        out.push_str(MATERIAL3D_PBR_DEFAULT_PRELUDE);
    }
    out.push_str(MATERIAL3D_TONEMAP_AND_UNLIT_PRELUDE);
    if statically_unlit {
        out.push_str(MATERIAL3D_SHADE_UNLIT_PRELUDE);
    } else {
        out.push_str(MATERIAL3D_LIGHTING_AND_SHADE_PRELUDE);
    }
    append_used_procedurals_prelude(&mut out, code);

    out.push_str("\n// --- Authored Material3D Hook WGSL ---\n");
    let body_start = out.len();
    out.push_str(authored_body);
    let body_end = out.len();
    if !authored_body.ends_with('\n') {
        out.push('\n');
    }

    if has_inputs && !has_explicit_input_uniform(code) {
        out.push_str("\n@group(1) @binding(0) var<uniform> input: Inputs;\n");
    }
    for (tex_binding, tex_name) in &group1_textures {
        if !(1..=4).contains(tex_binding) {
            continue;
        }
        let sampler_name = format!("{tex_name}_sampler");
        if !has_explicit_sampler(code, &sampler_name) && contains_ident(code, &sampler_name) {
            let sampler_binding = tex_binding + 8;
            out.push_str(&format!(
                "@group(1) @binding({sampler_binding}) var {sampler_name}: sampler;\n"
            ));
        }
    }

    out.push('\n');
    if has_vs_material {
        out.push_str(MATERIAL3D_VERTEX_WRAPPERS_WITH_VS);
    } else {
        out.push_str(MATERIAL3D_VERTEX_WRAPPERS_NO_VS);
    }
    out.push('\n');
    append_material3d_fragment_wrapper(&mut out, uses_pbr_default, statically_unlit);

    Ok(PreparedHookWgsl {
        wgsl: out,
        has_inputs_struct: has_inputs,
        annotations,
        passes,
        material_directive,
        directive_range_in_expanded,
        authored_body_in_expanded: body_start..body_end,
        authored_body_offset: directives.len(),
        rewrote_layer_subrect: false,
    })
}
