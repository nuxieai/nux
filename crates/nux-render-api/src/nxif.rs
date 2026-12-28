//! Zero-panic decoder and uniform UBO packer for canonical `NXIF` RSTB v4
//! section (`tag = 129`) emitted by Primer's shader hook compiler.

use std::collections::HashMap;

use crate::{ColorInt, ShaderAssetError};

/// Private RSTB v4 section tag carrying canonical `NXIF` shader hook metadata.
pub const NUX_INTERFACE_SECTION: u8 = 129;

const NXIF_MAGIC: [u8; 4] = *b"NXIF";
const NXIF_VERSION_V1: u8 = 1;
const NXIF_VERSION_V2: u8 = 2;
pub const NXIF_VERSION_V3: u8 = 3;
const MAX_INPUTS_UBO_BYTES: u32 = 4096;
/// Maximum number of named `@pass` stages permitted in one `NXIF` multi-pass DAG.
pub const MAX_NXIF_PASSES: usize = 8;
/// Maximum number of sampled pass/layer inputs declared by a single `@pass`.
pub const MAX_NXIF_PASS_READS: usize = 8;
/// Reserved pass-read token naming the captured `ShaderEffect` subtree (`nux_layer`).
pub const NUX_PASS_INPUT_LAYER: &str = "nux_layer";
/// Reserved pass-read token naming the previous frame's feedback output (`nux_prev`).
pub const NUX_PASS_INPUT_PREV: &str = "nux_prev";
/// Suffix marking a per-pass temporal feedback read from frame `t - 1` (`<pass>.prev`).
pub const NUX_PASS_PREV_SUFFIX: &str = ".prev";

/// If `read` is a per-pass temporal feedback token (`"<pass>.prev"`), returns
/// the target pass name (`"<pass>"`). Returns `None` for non-`.prev` tokens.
pub fn parse_pass_prev_read(read: &str) -> Option<&str> {
    read.strip_suffix(NUX_PASS_PREV_SUFFIX)
}

/// Which Primer shader hook contract a compiled shader targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ShaderHookKind {
    Surface = 0,
    LayerEffect = 1,
    Paint = 2,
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

/// Geometry source driven by the shader hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ShaderGeometryKind {
    Quad = 0,
    Grid = 1,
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

/// Supported uniform field types in `struct Inputs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum UniformFieldKind {
    F32 = 0,
    Vec2 = 1,
    Vec3 = 2,
    Vec4 = 3,
    Color = 4,
    Bool = 5,
    U32 = 6,
    I32 = 7,
}

impl UniformFieldKind {
    pub fn from_wire(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::F32),
            1 => Some(Self::Vec2),
            2 => Some(Self::Vec3),
            3 => Some(Self::Vec4),
            4 => Some(Self::Color),
            5 => Some(Self::Bool),
            6 => Some(Self::U32),
            7 => Some(Self::I32),
            _ => None,
        }
    }

    pub fn expected_byte_size(self) -> u32 {
        match self {
            Self::F32 | Self::Bool | Self::U32 | Self::I32 => 4,
            Self::Vec2 => 8,
            Self::Vec3 => 12,
            Self::Vec4 | Self::Color => 16,
        }
    }
}

/// Static read-liveness flags proven by interprocedural `naga` IR inspection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShaderReadFlags {
    pub uses_time: bool,
    pub uses_pointer: bool,
    pub uses_layer: bool,
    pub uses_prev: bool,
    pub uses_stroke_uv: bool,
    pub separate_glyphs: bool,
    /// True when every `nux_layer` sample in this `LayerEffect` shader maps
    /// through `NuxFrame` sub-rect UV scale/bounds (`_nux_layer_uv`), allowing
    /// the runtime to back `nux_layer` with a 64px-bucketed pooled canvas.
    pub supports_layer_subrect: bool,
}

impl ShaderReadFlags {
    pub fn from_bits(bits: u8) -> Option<Self> {
        if bits & !0x7F != 0 {
            return None;
        }
        Some(Self {
            uses_time: (bits & (1 << 0)) != 0,
            uses_pointer: (bits & (1 << 1)) != 0,
            uses_layer: (bits & (1 << 2)) != 0,
            uses_prev: (bits & (1 << 3)) != 0,
            uses_stroke_uv: (bits & (1 << 4)) != 0,
            separate_glyphs: (bits & (1 << 5)) != 0,
            supports_layer_subrect: (bits & (1 << 6)) != 0,
        })
    }

    pub fn to_bits(self) -> u8 {
        u8::from(self.uses_time)
            | (u8::from(self.uses_pointer) << 1)
            | (u8::from(self.uses_layer) << 2)
            | (u8::from(self.uses_prev) << 3)
            | (u8::from(self.uses_stroke_uv) << 4)
            | (u8::from(self.separate_glyphs) << 5)
            | (u8::from(self.supports_layer_subrect) << 6)
    }
}

/// Static material flags recorded in `NXIF` v3 for `ShaderHookKind::Material3d`.
///
/// Bit layout in 1 wire byte (`u8`):
/// - bit 0: `has_vertex_hook`
/// - bit 1: `supports_instancing`
/// - bit 2: `reads_shadow`
/// - bit 3: `unlit`
/// - bit 4: `double_sided`
/// - bits 5..=6: `alpha_mode` (`0 = Opaque`, `1 = Mask`, `2 = Blend`, `3 = Add`)
/// - bit 7: reserved `0`
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Material3dFlags {
    pub has_vertex_hook: bool,
    pub supports_instancing: bool,
    pub reads_shadow: bool,
    pub unlit: bool,
    pub double_sided: bool,
    /// 0 = Opaque, 1 = Mask, 2 = Blend, 3 = Add
    pub alpha_mode: u8,
}

impl Material3dFlags {
    pub const ALPHA_OPAQUE: u8 = 0;
    pub const ALPHA_MASK: u8 = 1;
    pub const ALPHA_BLEND: u8 = 2;
    pub const ALPHA_ADD: u8 = 3;

    pub fn from_bits(bits: u8) -> Option<Self> {
        if (bits & 0x80) != 0 {
            return None;
        }
        let alpha_mode = (bits >> 5) & 0x03;
        if alpha_mode > Self::ALPHA_ADD {
            return None;
        }
        Some(Self {
            has_vertex_hook: (bits & (1 << 0)) != 0,
            supports_instancing: (bits & (1 << 1)) != 0,
            reads_shadow: (bits & (1 << 2)) != 0,
            unlit: (bits & (1 << 3)) != 0,
            double_sided: (bits & (1 << 4)) != 0,
            alpha_mode,
        })
    }

    pub fn to_bits(self) -> u8 {
        u8::from(self.has_vertex_hook)
            | (u8::from(self.supports_instancing) << 1)
            | (u8::from(self.reads_shadow) << 2)
            | (u8::from(self.unlit) << 3)
            | (u8::from(self.double_sided) << 4)
            | ((self.alpha_mode & 0x03) << 5)
    }
}

/// One reflected field of `struct Inputs` at `@group(1) @binding(0)`.
#[derive(Debug, Clone, PartialEq)]
pub struct UniformField {
    pub name: String,
    pub kind: UniformFieldKind,
    pub byte_offset: u32,
    pub byte_size: u32,
    pub default: Option<[f32; 4]>,
    pub range: Option<(f32, f32)>,
}

/// One reflected user texture slot (`@group(1) @binding(1..=7)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureSlot {
    pub name: String,
    pub group: u8,
    pub binding: u8,
    pub sampled: bool,
}

/// One named `@pass` stage inside a multi-pass WGSL render-graph DAG.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderPassSpec {
    /// Logical pass name referenced by downstream `reads` (e.g. `"extract"`, `"blur_h"`, `"composite"`).
    pub name: String,
    /// Backing resolution scale relative to the surface dimensions (default `1.0`, e.g. `0.5` for half-res bloom).
    pub scale: f32,
    /// Fragment entry point name inside the compiled RSTB shader artifact (e.g. `"fs_extract"`).
    pub entry_point: String,
    /// Ordered list of prior pass names, `"nux_layer"`, or `"nux_prev"` sampled by this pass.
    pub reads: Vec<String>,
}

/// Validated, pruned, topologically sorted execution plan for a multi-pass WGSL DAG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiPassPlan {
    /// Indices into [`ShaderInterface::passes`] in topological execution order;
    /// the final output pass is last unless another reachable pass reads its
    /// same-frame output. Unreachable passes are pruned.
    pub execution_order: Vec<usize>,
    /// Indices into [`ShaderInterface::passes`] pruned because they are
    /// unreachable from the final output pass via `reads`.
    pub pruned_indices: Vec<usize>,
    /// `true` if any reachable pass samples `"nux_prev"`.
    pub uses_prev: bool,
    /// `true` if any reachable pass samples `"nux_layer"`.
    pub uses_layer: bool,
    /// Sorted, deduplicated indices into [`ShaderInterface::passes`] of
    /// reachable passes sampled via `<pass>.prev` temporal feedback.
    pub feedback_passes: Vec<usize>,
}

impl MultiPassPlan {
    /// Returns `true` when any reachable pass requires previous-frame feedback
    /// via either `"nux_prev"` or `<pass>.prev`.
    pub fn has_any_feedback(&self) -> bool {
        self.uses_prev || !self.feedback_passes.is_empty()
    }
}

#[inline]
fn is_non_same_frame_read(read: &str) -> bool {
    read == NUX_PASS_INPUT_LAYER
        || read == NUX_PASS_INPUT_PREV
        || parse_pass_prev_read(read).is_some()
}

#[cold]
#[inline(never)]
fn fmt_err(args: std::fmt::Arguments<'_>) -> String {
    std::fmt::format(args)
}

/// Validates a declared `@pass` list, prunes passes unreachable from the final
/// output pass via `reads` (including `<pass>.prev` temporal edges), and
/// returns a topological execution order over same-frame dependencies.
pub fn plan_multipass_dag(passes: &[ShaderPassSpec]) -> Result<MultiPassPlan, String> {
    if passes.is_empty() {
        return Ok(MultiPassPlan {
            execution_order: Vec::new(),
            pruned_indices: Vec::new(),
            uses_prev: false,
            uses_layer: false,
            feedback_passes: Vec::new(),
        });
    }
    if passes.len() > MAX_NXIF_PASSES {
        return Err(fmt_err(format_args!(
            "multi-pass shader declares {} passes, exceeding limit of {MAX_NXIF_PASSES}",
            passes.len()
        )));
    }

    let mut name_to_idx: Vec<(&str, usize)> = Vec::with_capacity(passes.len());
    for (idx, pass) in passes.iter().enumerate() {
        if pass.name.is_empty() {
            return Err(fmt_err(format_args!("pass {idx} has an empty name")));
        }
        if pass.name == NUX_PASS_INPUT_LAYER || pass.name == NUX_PASS_INPUT_PREV {
            return Err(fmt_err(format_args!(
                "pass {idx} uses reserved input name '{}'",
                pass.name
            )));
        }
        if parse_pass_prev_read(&pass.name).is_some() {
            return Err(fmt_err(format_args!(
                "pass {idx} name '{}' cannot end with '{NUX_PASS_PREV_SUFFIX}'",
                pass.name
            )));
        }
        if name_to_idx.iter().any(|&(n, _)| n == pass.name.as_str()) {
            return Err(fmt_err(format_args!("duplicate pass name '{}'", pass.name)));
        }
        name_to_idx.push((pass.name.as_str(), idx));
        if pass.entry_point.is_empty() {
            return Err(fmt_err(format_args!(
                "pass '{}' has an empty entry_point",
                pass.name
            )));
        }
        if !pass.scale.is_finite() || pass.scale <= 0.0 || pass.scale > 2.0 {
            return Err(fmt_err(format_args!(
                "pass '{}' has invalid scale {} (expected finite value in (0.0, 2.0])",
                pass.name, pass.scale
            )));
        }
        if pass.reads.len() > MAX_NXIF_PASS_READS {
            return Err(fmt_err(format_args!(
                "pass '{}' declares {} reads, exceeding limit of {MAX_NXIF_PASS_READS}",
                pass.name,
                pass.reads.len()
            )));
        }
    }

    fn find_pass_idx(name_to_idx: &[(&str, usize)], name: &str) -> Option<usize> {
        name_to_idx
            .iter()
            .find(|&&(n, _)| n == name)
            .map(|&(_, i)| i)
    }

    for pass in passes {
        for read in &pass.reads {
            if read.is_empty() {
                return Err(fmt_err(format_args!(
                    "pass '{}' has an empty read target",
                    pass.name
                )));
            }
            if read == NUX_PASS_INPUT_LAYER || read == NUX_PASS_INPUT_PREV {
                continue;
            }
            if let Some(target) = parse_pass_prev_read(read) {
                if target.is_empty()
                    || target == NUX_PASS_INPUT_LAYER
                    || target == NUX_PASS_INPUT_PREV
                {
                    return Err(fmt_err(format_args!(
                        "pass '{}' has invalid temporal feedback read target '{read}'",
                        pass.name
                    )));
                }
                if find_pass_idx(&name_to_idx, target).is_none() {
                    return Err(fmt_err(format_args!(
                        "pass '{}' reads unknown feedback pass '{target}'",
                        pass.name
                    )));
                }
                continue;
            }
            if read == &pass.name {
                return Err(fmt_err(format_args!(
                    "pass '{}' cannot directly read its own output (use '{}{NUX_PASS_PREV_SUFFIX}' or '{NUX_PASS_INPUT_PREV}' for feedback)",
                    pass.name, pass.name
                )));
            }
            if find_pass_idx(&name_to_idx, read.as_str()).is_none() {
                return Err(fmt_err(format_args!(
                    "pass '{}' reads unknown pass '{read}'",
                    pass.name
                )));
            }
        }
    }

    // 1. Reachability traversal from `final_idx` following BOTH same-frame
    //    reads and `<target>.prev` temporal edges so any simulation pass read
    //    only via `.prev` stays alive and is recorded in `feedback_passes`.
    let final_idx = passes.len() - 1;
    let mut reachable = vec![false; passes.len()];
    let mut feedback_mask = vec![false; passes.len()];
    let mut uses_prev = false;
    let mut uses_layer = false;
    let mut stack = vec![final_idx];
    reachable[final_idx] = true;
    while let Some(idx) = stack.pop() {
        for read in &passes[idx].reads {
            if read == NUX_PASS_INPUT_PREV {
                uses_prev = true;
                continue;
            }
            if read == NUX_PASS_INPUT_LAYER {
                uses_layer = true;
                continue;
            }
            if let Some(target) = parse_pass_prev_read(read) {
                if let Some(dep_idx) = find_pass_idx(&name_to_idx, target) {
                    feedback_mask[dep_idx] = true;
                    if !reachable[dep_idx] {
                        reachable[dep_idx] = true;
                        stack.push(dep_idx);
                    }
                }
                continue;
            }
            if let Some(dep_idx) = find_pass_idx(&name_to_idx, read.as_str())
                && !reachable[dep_idx]
            {
                reachable[dep_idx] = true;
                stack.push(dep_idx);
            }
        }
    }

    let pruned_indices: Vec<usize> = reachable
        .iter()
        .enumerate()
        .filter_map(|(idx, &is_reach)| (!is_reach).then_some(idx))
        .collect();
    let feedback_passes: Vec<usize> = feedback_mask
        .iter()
        .enumerate()
        .filter_map(|(idx, &is_fb)| is_fb.then_some(idx))
        .collect();

    // 2. Validate same-frame acyclicity across ALL passes (reachable and
    //    pruned) so malformed graphs never slip through. Temporal `.prev`
    //    reads come from frame `t - 1` and do not form same-frame cycles.
    fn check_same_frame_cycles(
        idx: usize,
        passes: &[ShaderPassSpec],
        name_to_idx: &[(&str, usize)],
        state: &mut [u8],
    ) -> Result<(), String> {
        state[idx] = 1;
        for read in &passes[idx].reads {
            if is_non_same_frame_read(read) {
                continue;
            }
            if let Some(dep_idx) = find_pass_idx(name_to_idx, read.as_str()) {
                match state[dep_idx] {
                    1 => {
                        return Err(fmt_err(format_args!(
                            "cyclic pass dependency detected between '{}' and '{}'",
                            passes[idx].name, passes[dep_idx].name
                        )));
                    }
                    0 => check_same_frame_cycles(dep_idx, passes, name_to_idx, state)?,
                    _ => {}
                }
            }
        }
        state[idx] = 2;
        Ok(())
    }

    let mut cycle_state = vec![0u8; passes.len()];
    for idx in 0..passes.len() {
        if cycle_state[idx] == 0 {
            check_same_frame_cycles(idx, passes, &name_to_idx, &mut cycle_state)?;
        }
    }

    // 3. Emit reachable passes in topological order over same-frame edges:
    //    - First: `final_idx`'s same-frame dependencies in `reads` order.
    //    - Second: remaining reachable passes that do NOT depend same-frame
    //      on `final_idx` (e.g. `.prev`-only simulation passes), so `final_idx`
    //      remains last whenever possible.
    //    - Third: `final_idx`.
    //    - Fourth: any reachable pass that reads `final_idx`'s same-frame output.
    fn same_frame_depends_on_final(
        idx: usize,
        final_idx: usize,
        passes: &[ShaderPassSpec],
        name_to_idx: &[(&str, usize)],
        memo: &mut [Option<bool>],
    ) -> bool {
        if let Some(cached) = memo[idx] {
            return cached;
        }
        let mut depends = false;
        for read in &passes[idx].reads {
            if is_non_same_frame_read(read) {
                continue;
            }
            if let Some(dep_idx) = find_pass_idx(name_to_idx, read.as_str())
                && (dep_idx == final_idx
                    || same_frame_depends_on_final(dep_idx, final_idx, passes, name_to_idx, memo))
            {
                depends = true;
                break;
            }
        }
        memo[idx] = Some(depends);
        depends
    }

    fn emit_topo(
        idx: usize,
        passes: &[ShaderPassSpec],
        name_to_idx: &[(&str, usize)],
        emitted: &mut [bool],
        execution_order: &mut Vec<usize>,
    ) {
        if emitted[idx] {
            return;
        }
        emitted[idx] = true;
        for read in &passes[idx].reads {
            if is_non_same_frame_read(read) {
                continue;
            }
            if let Some(dep_idx) = find_pass_idx(name_to_idx, read.as_str()) {
                emit_topo(dep_idx, passes, name_to_idx, emitted, execution_order);
            }
        }
        execution_order.push(idx);
    }

    let mut dep_memo = vec![None; passes.len()];
    let mut emitted = vec![false; passes.len()];
    let mut execution_order = Vec::with_capacity(passes.len());

    // Step 3a: same-frame deps of `final_idx` in declared `reads` order.
    for read in &passes[final_idx].reads {
        if is_non_same_frame_read(read) {
            continue;
        }
        if let Some(dep_idx) = find_pass_idx(&name_to_idx, read.as_str()) {
            emit_topo(
                dep_idx,
                passes,
                &name_to_idx,
                &mut emitted,
                &mut execution_order,
            );
        }
    }
    // Step 3b: reachable non-final passes independent of `final_idx` same-frame.
    for idx in 0..final_idx {
        if reachable[idx]
            && !emitted[idx]
            && !same_frame_depends_on_final(idx, final_idx, passes, &name_to_idx, &mut dep_memo)
        {
            emit_topo(
                idx,
                passes,
                &name_to_idx,
                &mut emitted,
                &mut execution_order,
            );
        }
    }
    // Step 3c: `final_idx` itself.
    if !emitted[final_idx] {
        emitted[final_idx] = true;
        execution_order.push(final_idx);
    }
    // Step 3d: any reachable pass that reads `final_idx` same-frame.
    for idx in 0..final_idx {
        if reachable[idx] && !emitted[idx] {
            emit_topo(
                idx,
                passes,
                &name_to_idx,
                &mut emitted,
                &mut execution_order,
            );
        }
    }

    Ok(MultiPassPlan {
        execution_order,
        pruned_indices,
        uses_prev,
        uses_layer,
        feedback_passes,
    })
}

/// Complete reflected interface decoded from the RSTB v4 `NXIF` section.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderInterface {
    pub hook_kind: ShaderHookKind,
    pub geometry: ShaderGeometryKind,
    pub reads: ShaderReadFlags,
    pub ubo_size: u32,
    pub fields: Vec<UniformField>,
    pub textures: Vec<TextureSlot>,
    /// Optional ordered list of named `@pass` stages (empty for legacy v1 single-pass shaders).
    pub passes: Vec<ShaderPassSpec>,
    /// `Material3D` static flags encoded in `NXIF` v3 (default for v1/v2 shaders).
    pub material_flags: Material3dFlags,
}

/// Typed runtime uniform value supplied from a `ShaderInput*` scene object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShaderUniformValue {
    Float(f32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    Color(ColorInt),
    Bool(bool),
    Int(i32),
    Uint(u32),
}

/// Canonical Group 0 `NuxFrame` UBO layout (96 bytes, 16-byte aligned), matching
/// `scripted-resource-compiler/src/shader/hooks.rs`.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct NuxFrameUniforms {
    /// Width and height of the shader surface in logical CSS pixels.
    pub size: [f32; 2],
    /// Elapsed shader clock in seconds (0 when paused or static).
    pub time: f32,
    /// Delta time since previous tick in seconds.
    pub dt: f32,
    /// Pointer position in surface-local logical pixels.
    pub pointer: [f32; 2],
    /// 1.0 when pointer is pressed, 0.0 otherwise.
    pub pointer_down: f32,
    /// Surface DPI scale factor.
    pub dpi: f32,
    /// Current scroll offset in logical pixels.
    pub scroll: [f32; 2],
    /// Safe-area insets (top, right, bottom, left) — packed as `[top, right]`, `[bottom, left]`.
    pub _pad0: [f32; 2],
    pub safe_area: [f32; 4],
    /// Active sub-rect UV scale `(active_w / backing_w, active_h / backing_h)` for `nux_layer`.
    pub layer_uv_scale: [f32; 2],
    /// Active sub-rect UV min clamp `(0.5 / backing_w, 0.5 / backing_h)` for `nux_layer`.
    pub layer_uv_min: [f32; 2],
    /// Active sub-rect UV max clamp `((active_w - 0.5) / backing_w, (active_h - 0.5) / backing_h)`.
    pub layer_uv_max: [f32; 2],
}

impl Default for NuxFrameUniforms {
    fn default() -> Self {
        Self {
            size: [0.0, 0.0],
            time: 0.0,
            dt: 0.0,
            pointer: [0.0, 0.0],
            pointer_down: 0.0,
            dpi: 0.0,
            scroll: [0.0, 0.0],
            _pad0: [0.0, 0.0],
            safe_area: [0.0; 4],
            layer_uv_scale: [1.0, 1.0],
            layer_uv_min: [0.0, 0.0],
            layer_uv_max: [1.0, 1.0],
        }
    }
}

impl NuxFrameUniforms {
    pub const BYTE_SIZE: usize = 96;

    /// Configures `nux_layer` UV sub-rect scale and half-texel edge clamp bounds
    /// for an active top-left sub-rectangle `[0..active_w, 0..active_h]` inside
    /// a pooled backing texture of `(backing_w, backing_h)`.
    pub fn set_layer_subrect(
        &mut self,
        active_w: u32,
        active_h: u32,
        backing_w: u32,
        backing_h: u32,
    ) {
        let bw = backing_w.max(1);
        let bh = backing_h.max(1);
        let aw = active_w.clamp(1, bw) as f32;
        let ah = active_h.clamp(1, bh) as f32;
        let bwf = bw as f32;
        let bhf = bh as f32;
        let half_u = 0.5 / bwf;
        let half_v = 0.5 / bhf;
        self.layer_uv_scale = [aw / bwf, ah / bhf];
        self.layer_uv_min = [half_u, half_v];
        self.layer_uv_max = [
            ((aw - 0.5) / bwf).max(half_u),
            ((ah - 0.5) / bhf).max(half_v),
        ];
    }

    /// Resets `nux_layer` UV sub-rect transform back to full `[0..1, 0..1]` identity.
    pub fn reset_layer_subrect(&mut self) {
        self.layer_uv_scale = [1.0, 1.0];
        self.layer_uv_min = [0.0, 0.0];
        self.layer_uv_max = [1.0, 1.0];
    }

    pub fn to_le_bytes(self) -> [u8; Self::BYTE_SIZE] {
        let mut out = [0u8; Self::BYTE_SIZE];
        // Layout matches Primer's `struct NuxFrame` (96 bytes, 16-byte aligned):
        //   0..32:  time, dt, width, height, pixel_ratio, pointer_x, pointer_y, pointer_down
        //   32..64: scroll, pad0, safe_area
        //   64..80: layer_uv_scale.xy, layer_uv_min.xy
        //   80..96: layer_uv_max.xy, 0.0, 0.0
        let floats = [
            self.time,
            self.dt,
            self.size[0],
            self.size[1],
            self.dpi,
            self.pointer[0],
            self.pointer[1],
            self.pointer_down,
            self.scroll[0],
            self.scroll[1],
            self._pad0[0],
            self._pad0[1],
            self.safe_area[0],
            self.safe_area[1],
            self.safe_area[2],
            self.safe_area[3],
            self.layer_uv_scale[0],
            self.layer_uv_scale[1],
            self.layer_uv_min[0],
            self.layer_uv_min[1],
            self.layer_uv_max[0],
            self.layer_uv_max[1],
            0.0,
            0.0,
        ];
        for (i, f) in floats.iter().enumerate() {
            let start = i * 4;
            out[start..start + 4].copy_from_slice(&f.to_le_bytes());
        }
        out
    }
}

fn color_int_to_rgba_f32(color: ColorInt) -> [f32; 4] {
    let a = ((color >> 24) & 0xFF) as f32 / 255.0;
    let r = ((color >> 16) & 0xFF) as f32 / 255.0;
    let g = ((color >> 8) & 0xFF) as f32 / 255.0;
    let b = (color & 0xFF) as f32 / 255.0;
    [r, g, b, a]
}

fn clamp_range(v: f32, range: Option<(f32, f32)>) -> f32 {
    if !v.is_finite() {
        return range.map_or(0.0, |(lo, _)| lo);
    }
    match range {
        Some((lo, hi)) => v.clamp(lo, hi),
        None => v,
    }
}

fn clamp_u32_range(v: u32, range: Option<(f32, f32)>) -> u32 {
    let Some((lo, hi)) = range else {
        return v;
    };
    let lo_f = f64::from(lo);
    let hi_f = f64::from(hi);
    let lo_u = if !lo_f.is_finite() || lo_f <= 0.0 {
        0u32
    } else if lo_f >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        lo_f.ceil() as u32
    };
    let hi_u = if !hi_f.is_finite() || hi_f >= f64::from(u32::MAX) {
        u32::MAX
    } else if hi_f <= 0.0 {
        0u32
    } else {
        hi_f.floor() as u32
    };
    if lo_u <= hi_u { v.clamp(lo_u, hi_u) } else { v }
}

fn clamp_i32_range(v: i32, range: Option<(f32, f32)>) -> i32 {
    let Some((lo, hi)) = range else {
        return v;
    };
    let lo_f = f64::from(lo);
    let hi_f = f64::from(hi);
    let lo_i = if !lo_f.is_finite() || lo_f <= f64::from(i32::MIN) {
        i32::MIN
    } else if lo_f >= f64::from(i32::MAX) {
        i32::MAX
    } else {
        lo_f.ceil() as i32
    };
    let hi_i = if !hi_f.is_finite() || hi_f >= f64::from(i32::MAX) {
        i32::MAX
    } else if hi_f <= f64::from(i32::MIN) {
        i32::MIN
    } else {
        hi_f.floor() as i32
    };
    if lo_i <= hi_i { v.clamp(lo_i, hi_i) } else { v }
}

impl ShaderInterface {
    /// Plans and prunes this interface's named `@pass` DAG (empty plan when single-pass).
    pub fn plan_passes(&self) -> Result<MultiPassPlan, String> {
        plan_multipass_dag(&self.passes)
    }

    /// Returns `true` when this shader requires previous-frame feedback
    /// (`nux_prev` or any reachable `<pass>.prev`).
    ///
    /// For single-pass v1 interfaces, reflects `reads.uses_prev`.
    /// For multi-pass v2 DAGs, derives strictly from reachable (non-pruned)
    /// pass `reads` so a pruned pass never keeps allocating feedback targets or
    /// waking redraws even if the top-level bit was set.
    pub fn effective_uses_prev(&self) -> bool {
        if self.passes.is_empty() {
            self.reads.uses_prev
        } else {
            self.plan_passes().is_ok_and(|p| p.has_any_feedback())
        }
    }

    /// Alias for [`Self::effective_uses_prev`]: returns `true` whenever the
    /// shader requires continuous ping-pong feedback via `nux_prev` or
    /// reachable `<pass>.prev` reads.
    pub fn uses_feedback(&self) -> bool {
        self.effective_uses_prev()
    }

    /// Returns `true` when this shader samples the captured layer (`nux_layer`).
    ///
    /// For single-pass v1 interfaces, reflects `reads.uses_layer`.
    /// For multi-pass v2 DAGs, derives strictly from reachable (non-pruned)
    /// pass `reads`.
    pub fn effective_uses_layer(&self) -> bool {
        if self.passes.is_empty() {
            self.reads.uses_layer
        } else {
            self.plan_passes().is_ok_and(|p| p.uses_layer)
        }
    }

    /// Packs `values` (keyed by `Inputs` field name) into a 16-byte-aligned UBO
    /// buffer sized `self.ubo_size`, applying field defaults and range clamps.
    pub fn pack_inputs_ubo(&self, values: &HashMap<String, ShaderUniformValue>) -> Vec<u8> {
        self.pack_inputs_ubo_dyn(&|name| values.get(name).copied())
    }

    /// Packs input overrides resolved via `lookup` into a 16-byte-aligned UBO
    /// buffer sized `self.ubo_size`, avoiding `HashMap<String, ShaderUniformValue>`
    /// monomorphization for internal compact-map callers.
    #[inline(never)]
    pub fn pack_inputs_ubo_dyn(
        &self,
        lookup: &dyn Fn(&str) -> Option<ShaderUniformValue>,
    ) -> Vec<u8> {
        fn write_f32s(slot: &mut [u8], vals: &[f32], range: Option<(f32, f32)>) {
            for (i, &comp) in vals.iter().enumerate() {
                let v = clamp_range(comp, range);
                if let Some(dst) = slot.get_mut(i * 4..i * 4 + 4) {
                    dst.copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        let mut buf = vec![0u8; self.ubo_size as usize];
        for field in &self.fields {
            let offset = field.byte_offset as usize;
            let size = field.byte_size as usize;
            let Some(slot) = buf.get_mut(offset..offset.saturating_add(size)) else {
                continue;
            };
            let override_val = lookup(&field.name);
            let scalar_word: Option<u32> = match field.kind {
                UniformFieldKind::F32 => {
                    let raw = match override_val {
                        Some(ShaderUniformValue::Float(v)) => v,
                        Some(ShaderUniformValue::Int(v)) => v as f32,
                        Some(ShaderUniformValue::Uint(v)) => v as f32,
                        _ => field.default.map_or(0.0, |d| d[0]),
                    };
                    write_f32s(slot, &[raw], field.range);
                    None
                }
                UniformFieldKind::Vec2 => {
                    let raw = match override_val {
                        Some(ShaderUniformValue::Vec2(v)) => v,
                        _ => field.default.map_or([0.0, 0.0], |d| [d[0], d[1]]),
                    };
                    write_f32s(slot, &raw, field.range);
                    None
                }
                UniformFieldKind::Vec3 => {
                    let raw = match override_val {
                        Some(ShaderUniformValue::Vec3(v)) => v,
                        _ => field
                            .default
                            .map_or([0.0, 0.0, 0.0], |d| [d[0], d[1], d[2]]),
                    };
                    write_f32s(slot, &raw, field.range);
                    None
                }
                UniformFieldKind::Vec4 => {
                    let raw = match override_val {
                        Some(ShaderUniformValue::Vec4(v)) => v,
                        Some(ShaderUniformValue::Color(c)) => color_int_to_rgba_f32(c),
                        _ => field.default.unwrap_or([0.0, 0.0, 0.0, 0.0]),
                    };
                    write_f32s(slot, &raw, field.range);
                    None
                }
                UniformFieldKind::Color => {
                    let raw = match override_val {
                        Some(ShaderUniformValue::Color(c)) => color_int_to_rgba_f32(c),
                        Some(ShaderUniformValue::Vec4(v)) => v,
                        _ => field.default.unwrap_or([1.0, 1.0, 1.0, 1.0]),
                    };
                    write_f32s(slot, &raw, field.range);
                    None
                }
                UniformFieldKind::Bool => Some(match override_val {
                    Some(ShaderUniformValue::Bool(v)) => u32::from(v),
                    Some(ShaderUniformValue::Float(v)) => u32::from(v != 0.0),
                    Some(ShaderUniformValue::Uint(v)) => u32::from(v != 0),
                    Some(ShaderUniformValue::Int(v)) => u32::from(v != 0),
                    _ => u32::from(field.default.is_some_and(|d| d[0] != 0.0)),
                }),
                UniformFieldKind::U32 => {
                    let raw: u32 = match override_val {
                        Some(ShaderUniformValue::Uint(v)) => v,
                        Some(ShaderUniformValue::Int(v)) => v.max(0) as u32,
                        Some(ShaderUniformValue::Float(v)) => {
                            let f = clamp_range(v, field.range);
                            if f <= 0.0 {
                                0
                            } else if f >= u32::MAX as f32 {
                                u32::MAX
                            } else {
                                f as u32
                            }
                        }
                        _ => field.default.map_or(0, |d| d[0].max(0.0) as u32),
                    };
                    Some(clamp_u32_range(raw, field.range))
                }
                UniformFieldKind::I32 => {
                    let raw: i32 = match override_val {
                        Some(ShaderUniformValue::Int(v)) => v,
                        Some(ShaderUniformValue::Uint(v)) => i32::try_from(v).unwrap_or(i32::MAX),
                        Some(ShaderUniformValue::Float(v)) => clamp_range(v, field.range) as i32,
                        _ => field.default.map_or(0, |d| d[0] as i32),
                    };
                    Some(clamp_i32_range(raw, field.range) as u32)
                }
            };
            if let Some(word) = scalar_word
                && let Some(dst) = slot.get_mut(0..4)
            {
                dst.copy_from_slice(&word.to_le_bytes());
            }
        }
        buf
    }
}

fn read_u8(bytes: &[u8], cursor: &mut usize) -> Option<u8> {
    let val = *bytes.get(*cursor)?;
    *cursor += 1;
    Some(val)
}

fn read_u16(bytes: &[u8], cursor: &mut usize) -> Option<u16> {
    let end = cursor.checked_add(2)?;
    let slice: [u8; 2] = bytes.get(*cursor..end)?.try_into().ok()?;
    *cursor = end;
    Some(u16::from_le_bytes(slice))
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> Option<u32> {
    let end = cursor.checked_add(4)?;
    let slice: [u8; 4] = bytes.get(*cursor..end)?.try_into().ok()?;
    *cursor = end;
    Some(u32::from_le_bytes(slice))
}

fn read_f32(bytes: &[u8], cursor: &mut usize) -> Option<f32> {
    let val = f32::from_bits(read_u32(bytes, cursor)?);
    val.is_finite().then_some(val)
}

fn read_string(bytes: &[u8], cursor: &mut usize) -> Option<String> {
    let len = usize::from(read_u16(bytes, cursor)?);
    let end = cursor.checked_add(len)?;
    let raw = bytes.get(*cursor..end)?;
    *cursor = end;
    std::str::from_utf8(raw).ok().map(str::to_owned)
}

fn write_string(out: &mut Vec<u8>, s: &str) -> Result<(), ShaderAssetError> {
    let len = u16::try_from(s.len())
        .map_err(|_| ShaderAssetError::new("NXIF string exceeds u16 length"))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

/// Encodes a [`ShaderInterface`] into canonical `NXIF` wire bytes.
///
/// Emits v1 bytes when `hook_kind != ShaderHookKind::Material3d` and `iface.passes`
/// is empty, v2 bytes when named `@pass` stages are present on non-`Material3d`
/// hooks, and v3 bytes (v2 stream + 1-byte `material_flags`) when
/// `hook_kind == ShaderHookKind::Material3d`.
pub fn encode_shader_interface(iface: &ShaderInterface) -> Result<Vec<u8>, ShaderAssetError> {
    if iface.ubo_size > MAX_INPUTS_UBO_BYTES || iface.ubo_size % 16 != 0 {
        return Err(ShaderAssetError::new("NXIF invalid ubo size or alignment"));
    }
    let field_count = u8::try_from(iface.fields.len())
        .map_err(|_| ShaderAssetError::new("NXIF field count exceeds u8"))?;
    let texture_count = u8::try_from(iface.textures.len())
        .map_err(|_| ShaderAssetError::new("NXIF texture count exceeds u8"))?;
    if !iface.passes.is_empty() {
        plan_multipass_dag(&iface.passes).map_err(ShaderAssetError::new)?;
    }
    if iface.hook_kind == ShaderHookKind::Material3d
        && iface.material_flags.alpha_mode > Material3dFlags::ALPHA_ADD
    {
        return Err(ShaderAssetError::new("NXIF invalid material3d alpha_mode"));
    }

    let version = if iface.hook_kind == ShaderHookKind::Material3d {
        NXIF_VERSION_V3
    } else if iface.passes.is_empty() {
        NXIF_VERSION_V1
    } else {
        NXIF_VERSION_V2
    };
    let mut out = Vec::new();
    out.extend_from_slice(&NXIF_MAGIC);
    out.push(version);
    out.push(iface.hook_kind as u8);
    out.push(iface.geometry as u8);
    out.push(iface.reads.to_bits());
    out.extend_from_slice(&iface.ubo_size.to_le_bytes());
    out.push(field_count);
    out.push(texture_count);

    for field in &iface.fields {
        if field.name.is_empty() {
            return Err(ShaderAssetError::new("NXIF empty field name"));
        }
        if field.byte_size < field.kind.expected_byte_size()
            || field
                .byte_offset
                .checked_add(field.byte_size)
                .is_none_or(|end| end > iface.ubo_size)
        {
            return Err(ShaderAssetError::new("NXIF field offset/size exceeds ubo"));
        }
        write_string(&mut out, &field.name)?;
        out.push(field.kind as u8);
        let meta_flags = u8::from(field.default.is_some()) | (u8::from(field.range.is_some()) << 1);
        out.push(meta_flags);
        out.extend_from_slice(&field.byte_offset.to_le_bytes());
        out.extend_from_slice(&field.byte_size.to_le_bytes());
        if let Some(default) = field.default {
            for v in default {
                if !v.is_finite() {
                    return Err(ShaderAssetError::new("NXIF non-finite default value"));
                }
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        if let Some((lo, hi)) = field.range {
            if !lo.is_finite() || !hi.is_finite() || lo > hi {
                return Err(ShaderAssetError::new("NXIF invalid field range"));
            }
            out.extend_from_slice(&lo.to_le_bytes());
            out.extend_from_slice(&hi.to_le_bytes());
        }
    }

    for tex in &iface.textures {
        if tex.name.is_empty() {
            return Err(ShaderAssetError::new("NXIF empty texture name"));
        }
        write_string(&mut out, &tex.name)?;
        out.push(tex.group);
        out.push(tex.binding);
        out.push(u8::from(tex.sampled));
    }

    if version >= NXIF_VERSION_V2 {
        let pass_count = u8::try_from(iface.passes.len())
            .map_err(|_| ShaderAssetError::new("NXIF pass count exceeds u8"))?;
        out.push(pass_count);
        for pass in &iface.passes {
            write_string(&mut out, &pass.name)?;
            write_string(&mut out, &pass.entry_point)?;
            out.extend_from_slice(&pass.scale.to_le_bytes());
            let read_count = u8::try_from(pass.reads.len())
                .map_err(|_| ShaderAssetError::new("NXIF pass read count exceeds u8"))?;
            out.push(read_count);
            for read in &pass.reads {
                write_string(&mut out, read)?;
            }
        }
    }

    if version == NXIF_VERSION_V3 {
        out.push(iface.material_flags.to_bits());
    }

    Ok(out)
}

#[cold]
#[inline(never)]
fn nxif_malformed(why: &str) -> ShaderAssetError {
    ShaderAssetError::new(format!("NXIF section malformed: {why}"))
}

struct NxifDecoder<'a> {
    bytes: &'a [u8],
    cursor: usize,
    err: Option<ShaderAssetError>,
}

impl<'a> NxifDecoder<'a> {
    #[cold]
    #[inline(never)]
    fn fail_record(&mut self, why: &str) {
        self.err = Some(nxif_malformed(why));
    }

    #[cold]
    #[inline]
    fn fail<T>(&mut self, why: &str) -> Result<T, ()> {
        self.fail_record(why);
        Err(())
    }

    #[inline(never)]
    fn read_u8(&mut self, why: &'static str) -> Result<u8, ()> {
        match read_u8(self.bytes, &mut self.cursor) {
            Some(v) => Ok(v),
            None => self.fail(why),
        }
    }

    #[inline(never)]
    fn read_u32(&mut self, why: &'static str) -> Result<u32, ()> {
        match read_u32(self.bytes, &mut self.cursor) {
            Some(v) => Ok(v),
            None => self.fail(why),
        }
    }

    #[inline(never)]
    fn read_f32(&mut self, why: &'static str) -> Result<f32, ()> {
        match read_f32(self.bytes, &mut self.cursor) {
            Some(v) => Ok(v),
            None => self.fail(why),
        }
    }

    #[inline(never)]
    fn read_string(&mut self, why: &'static str) -> Result<String, ()> {
        match read_string(self.bytes, &mut self.cursor) {
            Some(v) => Ok(v),
            None => self.fail(why),
        }
    }
}

/// Strictly decode canonical `NXIF` bytes (v1 single-pass, v2 multi-pass DAG,
/// or v3 `Material3D`) into a [`ShaderInterface`]. Rejects unknown versions,
/// invalid flags, out-of-bounds offsets, non-finite floats, cyclic/invalid pass
/// DAGs, and trailing bytes.
pub fn decode_shader_interface(bytes: &[u8]) -> Result<ShaderInterface, ShaderAssetError> {
    let mut dec = NxifDecoder {
        bytes,
        cursor: 4,
        err: None,
    };
    decode_shader_interface_inner(&mut dec)
        .map_err(|()| dec.err.unwrap_or_else(|| nxif_malformed("bad magic")))
}

fn decode_shader_interface_inner(dec: &mut NxifDecoder<'_>) -> Result<ShaderInterface, ()> {
    if dec.bytes.get(0..4) != Some(&NXIF_MAGIC[..]) {
        return dec.fail("bad magic");
    }
    let version = dec.read_u8("truncated version")?;
    if version != NXIF_VERSION_V1 && version != NXIF_VERSION_V2 && version != NXIF_VERSION_V3 {
        return dec.fail("unsupported version");
    }
    let hook_kind_raw = dec.read_u8("invalid hook kind")?;
    let Some(hook_kind) = ShaderHookKind::from_wire(hook_kind_raw) else {
        return dec.fail("invalid hook kind");
    };
    if version < NXIF_VERSION_V3 && hook_kind == ShaderHookKind::Material3d {
        return dec.fail("material3d hook requires NXIF v3");
    }
    if version == NXIF_VERSION_V3 && hook_kind != ShaderHookKind::Material3d {
        return dec.fail("NXIF v3 is only valid for material3d hooks");
    }
    let geometry_raw = dec.read_u8("invalid geometry kind")?;
    let Some(geometry) = ShaderGeometryKind::from_wire(geometry_raw) else {
        return dec.fail("invalid geometry kind");
    };
    let reads_raw = dec.read_u8("invalid read flags")?;
    let Some(reads) = ShaderReadFlags::from_bits(reads_raw) else {
        return dec.fail("invalid read flags");
    };
    let ubo_size = dec.read_u32("truncated ubo size")?;
    if ubo_size > MAX_INPUTS_UBO_BYTES || ubo_size % 16 != 0 {
        return dec.fail("invalid ubo size or alignment");
    }
    let field_count = usize::from(dec.read_u8("truncated field count")?);
    let texture_count = usize::from(dec.read_u8("truncated texture count")?);

    let mut fields = Vec::with_capacity(field_count);
    for _ in 0..field_count {
        let name = dec.read_string("truncated field name")?;
        if name.is_empty() {
            return dec.fail("empty field name");
        }
        let kind_raw = dec.read_u8("invalid field kind")?;
        let Some(kind) = UniformFieldKind::from_wire(kind_raw) else {
            return dec.fail("invalid field kind");
        };
        let meta_flags = dec.read_u8("truncated field flags")?;
        if meta_flags & !0x03 != 0 {
            return dec.fail("unknown field metadata bits");
        }
        let byte_offset = dec.read_u32("truncated byte offset")?;
        let byte_size = dec.read_u32("truncated byte size")?;
        if byte_size < kind.expected_byte_size()
            || byte_offset
                .checked_add(byte_size)
                .is_none_or(|end| end > ubo_size)
        {
            return dec.fail("field offset/size exceeds ubo");
        }
        let default = if (meta_flags & 1) != 0 {
            Some([
                dec.read_f32("invalid default[0]")?,
                dec.read_f32("invalid default[1]")?,
                dec.read_f32("invalid default[2]")?,
                dec.read_f32("invalid default[3]")?,
            ])
        } else {
            None
        };
        let range = if (meta_flags & 2) != 0 {
            let lo = dec.read_f32("invalid range lo")?;
            let hi = dec.read_f32("invalid range hi")?;
            if lo > hi {
                return dec.fail("range lo > hi");
            }
            Some((lo, hi))
        } else {
            None
        };
        fields.push(UniformField {
            name,
            kind,
            byte_offset,
            byte_size,
            default,
            range,
        });
    }

    let mut textures = Vec::with_capacity(texture_count);
    for _ in 0..texture_count {
        let name = dec.read_string("truncated texture name")?;
        if name.is_empty() {
            return dec.fail("empty texture name");
        }
        let group = dec.read_u8("truncated texture group")?;
        let binding = dec.read_u8("truncated texture binding")?;
        let sampled_byte = dec.read_u8("truncated texture sampled")?;
        if sampled_byte > 1 {
            return dec.fail("invalid texture sampled flag");
        }
        textures.push(TextureSlot {
            name,
            group,
            binding,
            sampled: sampled_byte == 1,
        });
    }

    let mut passes = Vec::new();
    if version >= NXIF_VERSION_V2 {
        let pass_count = usize::from(dec.read_u8("truncated pass count")?);
        if pass_count > MAX_NXIF_PASSES {
            return dec.fail("pass count exceeds limit");
        }
        passes.reserve(pass_count);
        for _ in 0..pass_count {
            let name = dec.read_string("truncated pass name")?;
            let entry_point = dec.read_string("truncated pass entry point")?;
            let scale = dec.read_f32("invalid pass scale")?;
            let read_count = usize::from(dec.read_u8("truncated pass read count")?);
            if read_count > MAX_NXIF_PASS_READS {
                return dec.fail("pass read count exceeds limit");
            }
            let mut pass_reads = Vec::with_capacity(read_count);
            for _ in 0..read_count {
                let target = dec.read_string("truncated pass read target")?;
                pass_reads.push(target);
            }
            passes.push(ShaderPassSpec {
                name,
                scale,
                entry_point,
                reads: pass_reads,
            });
        }
        if !passes.is_empty()
            && let Err(why) = plan_multipass_dag(&passes)
        {
            return dec.fail(&why);
        }
    }

    let material_flags = if version == NXIF_VERSION_V3 {
        let raw_flags = dec.read_u8("truncated material3d flags")?;
        let Some(flags) = Material3dFlags::from_bits(raw_flags) else {
            return dec.fail("invalid material3d flags");
        };
        flags
    } else {
        Material3dFlags::default()
    };

    if dec.cursor != dec.bytes.len() {
        return dec.fail("trailing bytes");
    }

    Ok(ShaderInterface {
        hook_kind,
        geometry,
        reads,
        ubo_size,
        fields,
        textures,
        passes,
        material_flags,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_nxif_bytes() -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"NXIF");
        b.push(1); // version
        b.push(ShaderHookKind::Surface as u8);
        b.push(ShaderGeometryKind::Quad as u8);
        b.push(
            ShaderReadFlags {
                uses_time: true,
                uses_pointer: false,
                uses_layer: false,
                uses_prev: false,
                uses_stroke_uv: false,
                separate_glyphs: false,
                supports_layer_subrect: false,
            }
            .to_bits(),
        );
        b.extend_from_slice(&32u32.to_le_bytes()); // ubo_size
        b.push(2); // field_count
        b.push(1); // texture_count

        // Field 0: speed: f32 @ 0, default=0.5, range=0..2
        b.extend_from_slice(&5u16.to_le_bytes());
        b.extend_from_slice(b"speed");
        b.push(UniformFieldKind::F32 as u8);
        b.push(0x03); // has default + range
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&4u32.to_le_bytes());
        for v in [0.5f32, 0.0, 0.0, 0.0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&0.0f32.to_le_bytes());
        b.extend_from_slice(&2.0f32.to_le_bytes());

        // Field 1: tint: Color @ 16, default=[1, 0, 0, 1]
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(b"tint");
        b.push(UniformFieldKind::Color as u8);
        b.push(0x01); // default only
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&16u32.to_le_bytes());
        for v in [1.0f32, 0.0, 0.0, 1.0] {
            b.extend_from_slice(&v.to_le_bytes());
        }

        // Texture 0: art @ (1, 1)
        b.extend_from_slice(&3u16.to_le_bytes());
        b.extend_from_slice(b"art");
        b.push(1);
        b.push(1);
        b.push(1);
        b
    }

    #[test]
    fn decodes_nxif_and_packs_ubo_with_defaults_and_clamping() {
        let bytes = sample_nxif_bytes();
        let iface = decode_shader_interface(&bytes).expect("valid NXIF");
        assert_eq!(iface.hook_kind, ShaderHookKind::Surface);
        assert_eq!(iface.geometry, ShaderGeometryKind::Quad);
        assert!(iface.reads.uses_time);
        assert!(!iface.reads.uses_pointer);
        assert_eq!(iface.ubo_size, 32);
        assert_eq!(iface.fields.len(), 2);
        assert_eq!(iface.textures.len(), 1);

        // Default packing (no overrides)
        let ubo_default = iface.pack_inputs_ubo(&HashMap::new());
        assert_eq!(ubo_default.len(), 32);
        assert_eq!(
            f32::from_le_bytes(ubo_default[0..4].try_into().unwrap()),
            0.5
        );
        assert_eq!(
            f32::from_le_bytes(ubo_default[16..20].try_into().unwrap()),
            1.0
        );

        // Override packing with clamping + ColorInt conversion (0xFF0080FF -> r=0, g=128/255, b=1, a=1)
        let mut overrides = HashMap::new();
        overrides.insert("speed".to_owned(), ShaderUniformValue::Float(99.0));
        overrides.insert("tint".to_owned(), ShaderUniformValue::Color(0xFF00_80FF));
        let ubo = iface.pack_inputs_ubo(&overrides);
        assert_eq!(f32::from_le_bytes(ubo[0..4].try_into().unwrap()), 2.0);
        assert_eq!(f32::from_le_bytes(ubo[16..20].try_into().unwrap()), 0.0);
        assert!(
            (f32::from_le_bytes(ubo[20..24].try_into().unwrap()) - (128.0 / 255.0)).abs() < 1e-6
        );
        assert_eq!(f32::from_le_bytes(ubo[24..28].try_into().unwrap()), 1.0);
        assert_eq!(f32::from_le_bytes(ubo[28..32].try_into().unwrap()), 1.0);
    }

    #[test]
    fn rejects_malformed_and_trailing_nxif() {
        assert!(decode_shader_interface(b"").is_err());
        assert!(decode_shader_interface(b"NOPE").is_err());
        let mut trailing = sample_nxif_bytes();
        trailing.push(0);
        assert!(decode_shader_interface(&trailing).is_err());
        let truncated = &sample_nxif_bytes()[..12];
        assert!(decode_shader_interface(truncated).is_err());
    }

    #[test]
    fn packs_nux_frame_in_primer_abi_field_order() {
        let mut frame = NuxFrameUniforms {
            size: [320.0, 240.0],
            time: 1.25,
            dt: 0.016,
            pointer: [42.0, 84.0],
            pointer_down: 1.0,
            dpi: 2.0,
            scroll: [10.0, 20.0],
            _pad0: [0.0, 0.0],
            safe_area: [1.0, 2.0, 3.0, 4.0],
            ..NuxFrameUniforms::default()
        };
        frame.set_layer_subrect(145, 95, 192, 128);
        let bytes = frame.to_le_bytes();
        let read_f32 =
            |offset: usize| f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        assert_eq!(read_f32(0), 1.25); // time
        assert_eq!(read_f32(4), 0.016); // dt
        assert_eq!(read_f32(8), 320.0); // width
        assert_eq!(read_f32(12), 240.0); // height
        assert_eq!(read_f32(16), 2.0); // pixel_ratio
        assert_eq!(read_f32(20), 42.0); // pointer_x
        assert_eq!(read_f32(24), 84.0); // pointer_y
        assert_eq!(read_f32(28), 1.0); // pointer_down
        assert!((read_f32(64) - 145.0 / 192.0).abs() < 1e-6); // layer_uv_scale.x
        assert!((read_f32(68) - 95.0 / 128.0).abs() < 1e-6); // layer_uv_scale.y
        assert!((read_f32(72) - 0.5 / 192.0).abs() < 1e-6); // layer_uv_min.x
        assert!((read_f32(76) - 0.5 / 128.0).abs() < 1e-6); // layer_uv_min.y
        assert!((read_f32(80) - 144.5 / 192.0).abs() < 1e-6); // layer_uv_max.x
        assert!((read_f32(84) - 94.5 / 128.0).abs() < 1e-6); // layer_uv_max.y
        assert_eq!(ShaderReadFlags::from_bits(0x80), None);
        assert!(
            ShaderReadFlags::from_bits(0x40)
                .expect("bit 6 is supports_layer_subrect")
                .supports_layer_subrect
        );
    }

    #[test]
    fn clamps_typed_integer_uniforms_without_f32_precision_loss() {
        let iface = ShaderInterface {
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags::default(),
            ubo_size: 16,
            fields: vec![
                UniformField {
                    name: "count".to_owned(),
                    kind: UniformFieldKind::I32,
                    byte_offset: 0,
                    byte_size: 4,
                    default: Some([2.0, 0.0, 0.0, 0.0]),
                    range: Some((-5.0, 10.0)),
                },
                UniformField {
                    name: "seed".to_owned(),
                    kind: UniformFieldKind::U32,
                    byte_offset: 4,
                    byte_size: 4,
                    default: Some([0.0, 0.0, 0.0, 0.0]),
                    range: None,
                },
                UniformField {
                    name: "steps".to_owned(),
                    kind: UniformFieldKind::U32,
                    byte_offset: 8,
                    byte_size: 4,
                    default: Some([4.0, 0.0, 0.0, 0.0]),
                    range: Some((1.0, 8.0)),
                },
            ],
            textures: Vec::new(),
            passes: Vec::new(),
            material_flags: Material3dFlags::default(),
        };
        let mut overrides = HashMap::new();
        overrides.insert("count".to_owned(), ShaderUniformValue::Int(99));
        overrides.insert("seed".to_owned(), ShaderUniformValue::Uint(3_000_000_001));
        overrides.insert("steps".to_owned(), ShaderUniformValue::Uint(50));
        let ubo = iface.pack_inputs_ubo(&overrides);
        assert_eq!(i32::from_le_bytes(ubo[0..4].try_into().unwrap()), 10);
        assert_eq!(
            u32::from_le_bytes(ubo[4..8].try_into().unwrap()),
            3_000_000_001
        );
        assert_eq!(u32::from_le_bytes(ubo[8..12].try_into().unwrap()), 8);
    }

    #[test]
    fn roundtrips_legacy_v1_and_multipass_v2_nxif() {
        // Legacy v1 single-pass interface (passes empty -> encodes as version 1).
        let legacy = decode_shader_interface(&sample_nxif_bytes()).expect("valid v1 NXIF");
        assert!(legacy.passes.is_empty());
        let reencoded_v1 = encode_shader_interface(&legacy).expect("encode v1");
        assert_eq!(reencoded_v1[4], NXIF_VERSION_V1);
        assert_eq!(
            decode_shader_interface(&reencoded_v1).expect("decode reencoded v1"),
            legacy
        );

        // Multi-pass v2 interface with named `@pass` bloom DAG.
        let mut multipass = legacy.clone();
        multipass.hook_kind = ShaderHookKind::LayerEffect;
        multipass.reads.uses_layer = true;
        multipass.passes = vec![
            ShaderPassSpec {
                name: "extract".to_owned(),
                scale: 1.0,
                entry_point: "fs_extract".to_owned(),
                reads: vec![NUX_PASS_INPUT_LAYER.to_owned()],
            },
            ShaderPassSpec {
                name: "blur_h".to_owned(),
                scale: 0.5,
                entry_point: "fs_blur_h".to_owned(),
                reads: vec!["extract".to_owned()],
            },
            ShaderPassSpec {
                name: "blur_v".to_owned(),
                scale: 0.5,
                entry_point: "fs_blur_v".to_owned(),
                reads: vec!["blur_h".to_owned()],
            },
            ShaderPassSpec {
                name: "composite".to_owned(),
                scale: 1.0,
                entry_point: "fs_composite".to_owned(),
                reads: vec![NUX_PASS_INPUT_LAYER.to_owned(), "blur_v".to_owned()],
            },
        ];

        let v2_bytes = encode_shader_interface(&multipass).expect("encode v2");
        assert_eq!(v2_bytes[4], NXIF_VERSION_V2);
        let decoded = decode_shader_interface(&v2_bytes).expect("decode v2");
        assert_eq!(decoded, multipass);
        assert_eq!(decoded.passes.len(), 4);
        assert_eq!(decoded.passes[1].name, "blur_h");
        assert_eq!(decoded.passes[1].scale, 0.5);
        assert_eq!(decoded.passes[3].reads, vec!["nux_layer", "blur_v"]);
    }

    #[test]
    fn prunes_unreachable_passes_and_sorts_dag_topologically() {
        // Passes declared out of dependency order, with a diamond dependency
        // (`extract` -> `blur_a`, `blur_b` -> `composite`) and two unreachable
        // dead passes (`dead_prev` reading `nux_prev` and `dead_leaf`).
        let passes = vec![
            ShaderPassSpec {
                name: "dead_prev".to_owned(),
                scale: 1.0,
                entry_point: "fs_dead_prev".to_owned(),
                reads: vec![NUX_PASS_INPUT_PREV.to_owned()],
            },
            ShaderPassSpec {
                name: "blur_b".to_owned(),
                scale: 0.5,
                entry_point: "fs_blur_b".to_owned(),
                reads: vec!["extract".to_owned()],
            },
            ShaderPassSpec {
                name: "dead_leaf".to_owned(),
                scale: 2.0,
                entry_point: "fs_dead_leaf".to_owned(),
                reads: vec!["dead_prev".to_owned()],
            },
            ShaderPassSpec {
                name: "blur_a".to_owned(),
                scale: 0.5,
                entry_point: "fs_blur_a".to_owned(),
                reads: vec!["extract".to_owned()],
            },
            ShaderPassSpec {
                name: "extract".to_owned(),
                scale: 1.0,
                entry_point: "fs_extract".to_owned(),
                reads: vec![NUX_PASS_INPUT_LAYER.to_owned()],
            },
            ShaderPassSpec {
                name: "composite".to_owned(),
                scale: 1.0,
                entry_point: "fs_composite".to_owned(),
                reads: vec!["blur_a".to_owned(), "blur_b".to_owned()],
            },
        ];

        let plan = plan_multipass_dag(&passes).expect("valid DAG");
        let exec_names: Vec<&str> = plan
            .execution_order
            .iter()
            .map(|&i| passes[i].name.as_str())
            .collect();
        assert_eq!(exec_names, vec!["extract", "blur_a", "blur_b", "composite"]);

        let pruned_names: Vec<&str> = plan
            .pruned_indices
            .iter()
            .map(|&i| passes[i].name.as_str())
            .collect();
        assert_eq!(pruned_names, vec!["dead_prev", "dead_leaf"]);

        // Only reachable passes determine `uses_layer` / `uses_prev`!
        assert!(plan.uses_layer);
        assert!(
            !plan.uses_prev,
            "pruned dead_prev must not mark plan.uses_prev"
        );
    }

    #[test]
    fn rejects_invalid_multipass_dags() {
        // Cycle: a -> b -> a
        let cyclic = vec![
            ShaderPassSpec {
                name: "a".to_owned(),
                scale: 1.0,
                entry_point: "fs_a".to_owned(),
                reads: vec!["b".to_owned()],
            },
            ShaderPassSpec {
                name: "b".to_owned(),
                scale: 1.0,
                entry_point: "fs_b".to_owned(),
                reads: vec!["a".to_owned()],
            },
        ];
        assert!(plan_multipass_dag(&cyclic).unwrap_err().contains("cyclic"));

        // Self-read (must use nux_prev)
        let self_read = vec![ShaderPassSpec {
            name: "a".to_owned(),
            scale: 1.0,
            entry_point: "fs_a".to_owned(),
            reads: vec!["a".to_owned()],
        }];
        assert!(
            plan_multipass_dag(&self_read)
                .unwrap_err()
                .contains("nux_prev")
        );

        // Unknown read target
        let unknown = vec![ShaderPassSpec {
            name: "final".to_owned(),
            scale: 1.0,
            entry_point: "fs_final".to_owned(),
            reads: vec!["does_not_exist".to_owned()],
        }];
        assert!(
            plan_multipass_dag(&unknown)
                .unwrap_err()
                .contains("unknown pass")
        );

        // Reserved pass name
        let reserved = vec![ShaderPassSpec {
            name: NUX_PASS_INPUT_LAYER.to_owned(),
            scale: 1.0,
            entry_point: "fs_layer".to_owned(),
            reads: vec![],
        }];
        assert!(
            plan_multipass_dag(&reserved)
                .unwrap_err()
                .contains("reserved")
        );

        // Duplicate pass names
        let dup = vec![
            ShaderPassSpec {
                name: "dup".to_owned(),
                scale: 1.0,
                entry_point: "fs_1".to_owned(),
                reads: vec![],
            },
            ShaderPassSpec {
                name: "dup".to_owned(),
                scale: 1.0,
                entry_point: "fs_2".to_owned(),
                reads: vec![],
            },
        ];
        assert!(plan_multipass_dag(&dup).unwrap_err().contains("duplicate"));

        // Invalid scale
        let bad_scale = vec![ShaderPassSpec {
            name: "p".to_owned(),
            scale: 0.0,
            entry_point: "fs_p".to_owned(),
            reads: vec![],
        }];
        assert!(
            plan_multipass_dag(&bad_scale)
                .unwrap_err()
                .contains("invalid scale")
        );

        // Pass name ending with `.prev` is rejected.
        let bad_name = vec![ShaderPassSpec {
            name: "sim.prev".to_owned(),
            scale: 1.0,
            entry_point: "fs_sim".to_owned(),
            reads: vec![],
        }];
        assert!(plan_multipass_dag(&bad_name).unwrap_err().contains(".prev"));

        // Invalid `.prev` targets: empty, reserved (`nux_layer.prev`, `nux_prev.prev`), unknown.
        for bad_read in [".prev", "nux_layer.prev", "nux_prev.prev", "missing.prev"] {
            let passes = vec![ShaderPassSpec {
                name: "main".to_owned(),
                scale: 1.0,
                entry_point: "fs_main".to_owned(),
                reads: vec![bad_read.to_owned()],
            }];
            assert!(
                plan_multipass_dag(&passes).is_err(),
                "expected error for read target '{bad_read}'"
            );
        }

        // Same-frame cycle still rejected even when another pass uses `.prev`.
        let cycle_with_prev = vec![
            ShaderPassSpec {
                name: "sim".to_owned(),
                scale: 1.0,
                entry_point: "fs_sim".to_owned(),
                reads: vec!["sim.prev".to_owned(), "b".to_owned()],
            },
            ShaderPassSpec {
                name: "b".to_owned(),
                scale: 1.0,
                entry_point: "fs_b".to_owned(),
                reads: vec!["sim".to_owned()],
            },
            ShaderPassSpec {
                name: "display".to_owned(),
                scale: 1.0,
                entry_point: "fs_display".to_owned(),
                reads: vec!["sim".to_owned()],
            },
        ];
        assert!(
            plan_multipass_dag(&cycle_with_prev)
                .unwrap_err()
                .contains("cyclic")
        );
    }

    #[test]
    fn plans_per_pass_temporal_prev_feedback_without_cycles_and_keeps_reachable_passes() {
        assert_eq!(parse_pass_prev_read("sim.prev"), Some("sim"));
        assert_eq!(parse_pass_prev_read("nux_prev"), None);
        assert_eq!(parse_pass_prev_read("sim"), None);

        // 1. Self-feedback simulation pass read by final display pass.
        let self_fb = vec![
            ShaderPassSpec {
                name: "sim".to_owned(),
                scale: 0.5,
                entry_point: "fs_sim".to_owned(),
                reads: vec!["sim.prev".to_owned()],
            },
            ShaderPassSpec {
                name: "display".to_owned(),
                scale: 1.0,
                entry_point: "fs_display".to_owned(),
                reads: vec!["sim".to_owned()],
            },
        ];
        let plan = plan_multipass_dag(&self_fb).expect("valid self-feedback DAG");
        assert_eq!(plan.execution_order, vec![0, 1]);
        assert!(plan.pruned_indices.is_empty());
        assert!(!plan.uses_prev);
        assert_eq!(plan.feedback_passes, vec![0]);
        assert!(plan.has_any_feedback());

        // 2. Pass read ONLY via `<pass>.prev` must remain reachable (not pruned!).
        let prev_only = vec![
            ShaderPassSpec {
                name: "sim".to_owned(),
                scale: 1.0,
                entry_point: "fs_sim".to_owned(),
                reads: vec!["sim.prev".to_owned()],
            },
            ShaderPassSpec {
                name: "display".to_owned(),
                scale: 1.0,
                entry_point: "fs_display".to_owned(),
                reads: vec!["sim.prev".to_owned()],
            },
        ];
        let plan_prev_only = plan_multipass_dag(&prev_only).expect("valid .prev-only DAG");
        assert_eq!(plan_prev_only.execution_order, vec![0, 1]);
        assert!(plan_prev_only.pruned_indices.is_empty());
        assert_eq!(plan_prev_only.feedback_passes, vec![0]);

        // 3. Mutual temporal ping-pong (`a` reads `b.prev`, `b` reads `a.prev`) is acyclic!
        let mutual = vec![
            ShaderPassSpec {
                name: "a".to_owned(),
                scale: 1.0,
                entry_point: "fs_a".to_owned(),
                reads: vec!["b.prev".to_owned()],
            },
            ShaderPassSpec {
                name: "b".to_owned(),
                scale: 1.0,
                entry_point: "fs_b".to_owned(),
                reads: vec!["a.prev".to_owned()],
            },
            ShaderPassSpec {
                name: "display".to_owned(),
                scale: 1.0,
                entry_point: "fs_display".to_owned(),
                reads: vec!["a".to_owned()],
            },
        ];
        let plan_mutual = plan_multipass_dag(&mutual).expect("valid mutual temporal DAG");
        assert_eq!(plan_mutual.execution_order, vec![0, 1, 2]);
        assert!(plan_mutual.pruned_indices.is_empty());
        assert_eq!(plan_mutual.feedback_passes, vec![0, 1]);

        // 4. Pruned pass using `<dead>.prev` does NOT mark `feedback_passes` or `effective_uses_prev`.
        let iface_pruned = ShaderInterface {
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags::default(),
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: vec![
                ShaderPassSpec {
                    name: "dead_sim".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_dead_sim".to_owned(),
                    reads: vec!["dead_sim.prev".to_owned()],
                },
                ShaderPassSpec {
                    name: "final".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_final".to_owned(),
                    reads: vec![],
                },
            ],
            material_flags: Material3dFlags::default(),
        };
        let plan_pruned = iface_pruned.plan_passes().expect("valid pruned DAG");
        assert_eq!(plan_pruned.pruned_indices, vec![0]);
        assert!(plan_pruned.feedback_passes.is_empty());
        assert!(!plan_pruned.has_any_feedback());
        assert!(!iface_pruned.effective_uses_prev());
        assert!(!iface_pruned.uses_feedback());

        // 5. NXIF v2 binary roundtrip preserves `<pass>.prev` reads.
        let iface_live = ShaderInterface {
            passes: self_fb,
            ..iface_pruned
        };
        assert!(iface_live.effective_uses_prev());
        assert!(iface_live.uses_feedback());
        let encoded = encode_shader_interface(&iface_live).expect("encode v2 with .prev");
        let decoded = decode_shader_interface(&encoded).expect("decode v2 with .prev");
        assert_eq!(decoded, iface_live);
    }

    #[test]
    fn roundtrips_nxif_v3_material3d_flags_and_rejects_malformed_bits() {
        // Verify exact 1-byte bit layout.
        let flags = Material3dFlags {
            has_vertex_hook: true,
            supports_instancing: true,
            reads_shadow: true,
            unlit: false,
            double_sided: true,
            alpha_mode: Material3dFlags::ALPHA_BLEND,
        };
        let expected_bits: u8 = (1 << 0) | (1 << 1) | (1 << 2) | (1 << 4) | (2 << 5);
        assert_eq!(flags.to_bits(), expected_bits);
        assert_eq!(Material3dFlags::from_bits(expected_bits), Some(flags));
        // Verify alpha_mode == ALPHA_ADD (3) round-trips and reserved bit 7 is rejected.
        let add_flags = Material3dFlags {
            alpha_mode: Material3dFlags::ALPHA_ADD,
            unlit: true,
            ..Material3dFlags::default()
        };
        assert_eq!(
            Material3dFlags::from_bits(add_flags.to_bits()),
            Some(add_flags)
        );
        assert_eq!(Material3dFlags::from_bits(0x80), None);

        // Encode/decode v3 round-trip.
        let mat_iface = ShaderInterface {
            hook_kind: ShaderHookKind::Material3d,
            geometry: ShaderGeometryKind::Custom,
            reads: ShaderReadFlags {
                uses_time: true,
                ..ShaderReadFlags::default()
            },
            ubo_size: 16,
            fields: vec![UniformField {
                name: "dissolve".to_owned(),
                kind: UniformFieldKind::F32,
                byte_offset: 0,
                byte_size: 4,
                default: Some([0.25, 0.0, 0.0, 0.0]),
                range: Some((0.0, 1.0)),
            }],
            textures: vec![TextureSlot {
                name: "noise_tex".to_owned(),
                group: 1,
                binding: 1,
                sampled: true,
            }],
            passes: Vec::new(),
            material_flags: flags,
        };
        let v3_bytes = encode_shader_interface(&mat_iface).expect("encode v3");
        assert_eq!(v3_bytes[4], NXIF_VERSION_V3);
        assert_eq!(v3_bytes[5], ShaderHookKind::Material3d as u8);
        assert_eq!(*v3_bytes.last().unwrap(), expected_bits);
        let decoded = decode_shader_interface(&v3_bytes).expect("decode v3");
        assert_eq!(decoded, mat_iface);

        // v1 bytes stay bit-for-bit identical when hook_kind != Material3d.
        let v1_raw = sample_nxif_bytes();
        let v1_iface = decode_shader_interface(&v1_raw).expect("decode v1");
        assert_eq!(v1_iface.material_flags, Material3dFlags::default());
        assert_eq!(
            encode_shader_interface(&v1_iface).expect("encode v1"),
            v1_raw
        );

        // Reject truncated v3, invalid material flags byte, trailing bytes, and v1/v2 with Material3d hook kind.
        assert!(decode_shader_interface(&v3_bytes[..v3_bytes.len() - 1]).is_err());
        let mut bad_reserved = v3_bytes.clone();
        *bad_reserved.last_mut().unwrap() |= 0x80;
        assert!(decode_shader_interface(&bad_reserved).is_err());
        let mut add_alpha = v3_bytes.clone();
        *add_alpha.last_mut().unwrap() = 3 << 5;
        let decoded_add = decode_shader_interface(&add_alpha).expect("alpha=add decodes");
        assert_eq!(
            decoded_add.material_flags.alpha_mode,
            Material3dFlags::ALPHA_ADD
        );
        let mut trailing = v3_bytes.clone();
        trailing.push(0);
        assert!(decode_shader_interface(&trailing).is_err());
        let mut v1_material = v1_raw.clone();
        v1_material[5] = ShaderHookKind::Material3d as u8;
        assert!(decode_shader_interface(&v1_material).is_err());
        let mut v3_surface = v3_bytes.clone();
        v3_surface[5] = ShaderHookKind::Surface as u8;
        assert!(decode_shader_interface(&v3_surface).is_err());

        // Reject invalid alpha_mode on encode.
        let mut invalid_mat = mat_iface.clone();
        invalid_mat.material_flags.alpha_mode = 4;
        assert!(encode_shader_interface(&invalid_mat).is_err());
    }
}
