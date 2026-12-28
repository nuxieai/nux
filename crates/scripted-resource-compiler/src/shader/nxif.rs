//! `naga 29` IR reflection, interprocedural static read analysis, and canonical
//! `NXIF` RSTB v4 section encoding (`tag = 129`) for Primer shader hooks.

use std::collections::{BTreeMap, BTreeSet};

use naga::proc::Layouter;
use serde::{Deserialize, Serialize};

use crate::shader::ShaderAssemblyError;
use crate::shader::hooks::{
    InputFieldAnnotation, ParsedMaterial3dDirective, ShaderGeometryKind, ShaderHookKind,
};

/// Private RSTB v4 section tag carrying canonical `NXIF` shader hook metadata.
/// Sits directly after `SECTION_SUPPLEMENTAL_REFLECTION` (`128`).
pub const SECTION_NUX_INTERFACE: u8 = 129;

pub(crate) const NXIF_MAGIC: [u8; 4] = *b"NXIF";
pub(crate) const NXIF_VERSION_V1: u8 = 1;
pub(crate) const NXIF_VERSION_V2: u8 = 2;
pub(crate) const NXIF_VERSION_V3: u8 = 3;
pub(crate) const MAX_INPUTS_UBO_BYTES: u32 = 4096;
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

/// Supported uniform field types in `struct Inputs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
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

    pub fn component_count(self) -> usize {
        match self {
            Self::F32 | Self::Bool | Self::U32 | Self::I32 => 1,
            Self::Vec2 => 2,
            Self::Vec3 => 3,
            Self::Vec4 | Self::Color => 4,
        }
    }
}

/// Static read-liveness flags proven by interprocedural `naga` IR inspection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderReadFlags {
    pub uses_time: bool,
    pub uses_pointer: bool,
    pub uses_layer: bool,
    pub uses_prev: bool,
    pub uses_stroke_uv: bool,
    pub separate_glyphs: bool,
    #[serde(default)]
    pub supports_layer_subrect: bool,
}

impl ShaderReadFlags {
    pub fn to_bits(self) -> u8 {
        (u8::from(self.uses_time))
            | (u8::from(self.uses_pointer) << 1)
            | (u8::from(self.uses_layer) << 2)
            | (u8::from(self.uses_prev) << 3)
            | (u8::from(self.uses_stroke_uv) << 4)
            | (u8::from(self.separate_glyphs) << 5)
            | (u8::from(self.supports_layer_subrect) << 6)
    }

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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Material3dFlags {
    pub has_vertex_hook: bool,
    pub supports_instancing: bool,
    pub reads_shadow: bool,
    pub unlit: bool,
    pub double_sided: bool,
    /// 0 = Opaque, 1 = Mask, 2 = Blend
    pub alpha_mode: u8,
}

impl Material3dFlags {
    pub const ALPHA_OPAQUE: u8 = 0;
    pub const ALPHA_MASK: u8 = 1;
    pub const ALPHA_BLEND: u8 = 2;
    pub const ALPHA_ADD: u8 = 3;

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn to_bits(self) -> u8 {
        u8::from(self.has_vertex_hook)
            | (u8::from(self.supports_instancing) << 1)
            | (u8::from(self.reads_shadow) << 2)
            | (u8::from(self.unlit) << 3)
            | (u8::from(self.double_sided) << 4)
            | ((self.alpha_mode & 0x03) << 5)
    }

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
}

/// One reflected field of `struct Inputs` at `@group(1) @binding(0)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UniformField {
    pub name: String,
    pub kind: UniformFieldKind,
    pub byte_offset: u32,
    pub byte_size: u32,
    pub default: Option<[f32; 4]>,
    pub range: Option<(f32, f32)>,
}

/// One reflected user texture slot (`@group(1) @binding(1..N)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextureSlot {
    pub name: String,
    pub group: u8,
    pub binding: u8,
    pub sampled: bool,
}

/// One named `@pass` stage inside a multi-pass WGSL render-graph DAG.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderPassSpec {
    /// Logical pass name referenced by downstream `reads` (e.g. `"extract"`, `"blur_h"`, `"composite"`).
    pub name: String,
    /// Backing resolution scale relative to the surface dimensions (default `1.0`, e.g. `0.5` for half-res bloom).
    pub scale: f32,
    /// Fragment entry point name inside the compiled RSTB shader artifact (e.g. `"fs_extract"`).
    pub entry_point: String,
    /// Ordered list of prior pass names, `"nux_layer"`, or `"nux_prev"` sampled by this pass
    /// (sorted by ascending Group 0 texture binding slot to match runtime ORE binding order).
    pub reads: Vec<String>,
}

/// Complete reflected interface emitted in the RSTB v4 `NXIF` section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderInterface {
    pub hook_kind: ShaderHookKind,
    pub geometry: ShaderGeometryKind,
    pub reads: ShaderReadFlags,
    pub ubo_size: u32,
    pub fields: Vec<UniformField>,
    pub textures: Vec<TextureSlot>,
    /// Optional ordered list of named `@pass` stages (empty for legacy v1 single-pass shaders).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passes: Vec<ShaderPassSpec>,
    /// `Material3D` static flags encoded in `NXIF` v3 (default for v1/v2 shaders).
    #[serde(default, skip_serializing_if = "Material3dFlags::is_default")]
    pub material_flags: Material3dFlags,
}

/// Validated, pruned, topologically sorted execution plan for a multi-pass WGSL DAG,
/// mirroring `nux_render_api::nxif::MultiPassPlan`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiPassPlan {
    /// Indices into [`ShaderInterface::passes`] in topological execution order;
    /// unreachable passes are pruned.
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

impl ShaderInterface {
    /// Plans and prunes this interface's named `@pass` DAG (empty plan when single-pass).
    pub fn plan_passes(&self) -> Result<MultiPassPlan, String> {
        validate_multipass_dag(&self.passes).map_err(|e| e.0)
    }

    /// Returns `true` whenever this shader requires continuous previous-frame
    /// feedback via `nux_prev` or any reachable `<pass>.prev` read.
    pub fn uses_feedback(&self) -> bool {
        if self.passes.is_empty() {
            self.reads.uses_prev
        } else {
            self.plan_passes().is_ok_and(|p| p.has_any_feedback())
        }
    }
}

/// Validates a multi-pass `@pass` DAG against the exact `nux-render-api` NXIF v2 contract:
/// pass/read count limits, unique non-reserved names, finite scale in `(0.0, 2.0]`,
/// valid same-frame and `<pass>.prev` temporal read targets (no same-frame self-read or
/// unknown pass), reachability pruning (following both same-frame and `.prev` edges), and
/// same-frame acyclicity across both reachable passes and pruned islands.
///
/// Mirrors `nux_render_api::nxif::plan_multipass_dag` 1-for-1.
pub(crate) fn validate_multipass_dag(
    passes: &[ShaderPassSpec],
) -> Result<MultiPassPlan, ShaderAssemblyError> {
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
        return Err(ShaderAssemblyError(format!(
            "multi-pass shader declares {} passes, exceeding limit of {MAX_NXIF_PASSES}",
            passes.len()
        )));
    }

    let mut name_to_idx: BTreeMap<&str, usize> = BTreeMap::new();
    for (idx, pass) in passes.iter().enumerate() {
        if pass.name.is_empty() {
            return Err(ShaderAssemblyError(format!("@pass {idx} has an empty name")));
        }
        if pass.name == NUX_PASS_INPUT_LAYER || pass.name == NUX_PASS_INPUT_PREV {
            return Err(ShaderAssemblyError(format!(
                "@pass {idx} uses reserved input name '{}'",
                pass.name
            )));
        }
        if parse_pass_prev_read(&pass.name).is_some() || pass.name.contains('.') {
            return Err(ShaderAssemblyError(format!(
                "@pass {idx} name '{}' cannot contain '.'",
                pass.name
            )));
        }
        if name_to_idx.insert(pass.name.as_str(), idx).is_some() {
            return Err(ShaderAssemblyError(format!(
                "duplicate @pass name '{}'",
                pass.name
            )));
        }
        if pass.entry_point.is_empty() {
            return Err(ShaderAssemblyError(format!(
                "@pass '{}' has an empty entry point",
                pass.name
            )));
        }
        if !pass.scale.is_finite() || pass.scale <= 0.0 || pass.scale > 2.0 {
            return Err(ShaderAssemblyError(format!(
                "@pass '{}' has invalid scale {} (expected finite value in (0.0, 2.0])",
                pass.name, pass.scale
            )));
        }
        if pass.reads.len() > MAX_NXIF_PASS_READS {
            return Err(ShaderAssemblyError(format!(
                "@pass '{}' declares {} reads, exceeding limit of {MAX_NXIF_PASS_READS}",
                pass.name,
                pass.reads.len()
            )));
        }
    }

    for pass in passes {
        for read in &pass.reads {
            if read.is_empty() {
                return Err(ShaderAssemblyError(format!(
                    "@pass '{}' has an empty read target",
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
                    return Err(ShaderAssemblyError(format!(
                        "@pass '{}' has invalid temporal feedback read target '{read}'",
                        pass.name
                    )));
                }
                if !name_to_idx.contains_key(target) {
                    return Err(ShaderAssemblyError(format!(
                        "@pass '{}' reads unknown feedback pass '{target}'",
                        pass.name
                    )));
                }
                continue;
            }
            if read == &pass.name {
                return Err(ShaderAssemblyError(format!(
                    "@pass '{}' cannot directly read its own output (use '{}{NUX_PASS_PREV_SUFFIX}' or '{NUX_PASS_INPUT_PREV}' for feedback)",
                    pass.name, pass.name
                )));
            }
            if !name_to_idx.contains_key(read.as_str()) {
                return Err(ShaderAssemblyError(format!(
                    "@pass '{}' reads unknown pass '{read}'",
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
                if let Some(&dep_idx) = name_to_idx.get(target) {
                    feedback_mask[dep_idx] = true;
                    if !reachable[dep_idx] {
                        reachable[dep_idx] = true;
                        stack.push(dep_idx);
                    }
                }
                continue;
            }
            if let Some(&dep_idx) = name_to_idx.get(read.as_str())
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
        name_to_idx: &BTreeMap<&str, usize>,
        state: &mut [u8],
    ) -> Result<(), ShaderAssemblyError> {
        state[idx] = 1;
        for read in &passes[idx].reads {
            if read == NUX_PASS_INPUT_LAYER
                || read == NUX_PASS_INPUT_PREV
                || parse_pass_prev_read(read).is_some()
            {
                continue;
            }
            if let Some(&dep_idx) = name_to_idx.get(read.as_str()) {
                match state[dep_idx] {
                    1 => {
                        return Err(ShaderAssemblyError(format!(
                            "cyclic @pass dependency detected between '{}' and '{}'",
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

    // 3. Emit reachable passes in topological order over same-frame edges,
    //    matching `nux_render_api::nxif::plan_multipass_dag`.
    fn same_frame_depends_on_final(
        idx: usize,
        final_idx: usize,
        passes: &[ShaderPassSpec],
        name_to_idx: &BTreeMap<&str, usize>,
        memo: &mut [Option<bool>],
    ) -> bool {
        if let Some(cached) = memo[idx] {
            return cached;
        }
        let mut depends = false;
        for read in &passes[idx].reads {
            if read == NUX_PASS_INPUT_LAYER
                || read == NUX_PASS_INPUT_PREV
                || parse_pass_prev_read(read).is_some()
            {
                continue;
            }
            if let Some(&dep_idx) = name_to_idx.get(read.as_str())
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
        name_to_idx: &BTreeMap<&str, usize>,
        emitted: &mut [bool],
        execution_order: &mut Vec<usize>,
    ) {
        if emitted[idx] {
            return;
        }
        emitted[idx] = true;
        for read in &passes[idx].reads {
            if read == NUX_PASS_INPUT_LAYER
                || read == NUX_PASS_INPUT_PREV
                || parse_pass_prev_read(read).is_some()
            {
                continue;
            }
            if let Some(&dep_idx) = name_to_idx.get(read.as_str()) {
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
        if read == NUX_PASS_INPUT_LAYER
            || read == NUX_PASS_INPUT_PREV
            || parse_pass_prev_read(read).is_some()
        {
            continue;
        }
        if let Some(&dep_idx) = name_to_idx.get(read.as_str()) {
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

/// Returns `true` when `spec` reads at least one upstream named `@pass` target
/// (not merely `nux_layer`, `nux_prev`, or its own `<self>.prev` feedback).
pub(crate) fn pass_reads_upstream_pass(spec: &ShaderPassSpec) -> bool {
    spec.reads.iter().any(|r| {
        r != NUX_PASS_INPUT_LAYER
            && r != NUX_PASS_INPUT_PREV
            && parse_pass_prev_read(r) != Some(spec.name.as_str())
    })
}

/// Selects the vertex entry point index in `module.entry_points` for a pass,
/// mirroring `nux_render_api::shader_hook_runner::select_pass_vertex_entry`
/// while refusing to pair a fullscreen post-processing pass with `vs_main`.
pub(crate) fn select_pass_vertex_entry_index(
    module: &naga::Module,
    pass_name: Option<&str>,
    requires_quad_vs: bool,
) -> Result<usize, ShaderAssemblyError> {
    let find_vs = |name: &str| {
        module
            .entry_points
            .iter()
            .position(|ep| ep.stage == naga::ShaderStage::Vertex && ep.name == name)
    };
    if let Some(pname) = pass_name {
        let per_pass = format!("vs_{pname}");
        if !(requires_quad_vs && per_pass == "vs_main")
            && let Some(idx) = find_vs(&per_pass)
        {
            return Ok(idx);
        }
    }
    if requires_quad_vs {
        for candidate in ["vs_quad", "vs_fullscreen", "vs_pass"] {
            if let Some(idx) = find_vs(candidate) {
                return Ok(idx);
            }
        }
        let pass_label = pass_name.unwrap_or("post");
        return Err(ShaderAssemblyError(format!(
            "post-processing @pass '{pass_label}' requires a fullscreen vertex entry point ('vs_{pass_label}', 'vs_quad', 'vs_fullscreen', or 'vs_pass')"
        )));
    }
    find_vs("vs_main")
        .or_else(|| {
            module
                .entry_points
                .iter()
                .position(|ep| ep.stage == naga::ShaderStage::Vertex)
        })
        .ok_or_else(|| {
            ShaderAssemblyError("WGSL hook module must provide '@vertex fn vs_main'".into())
        })
}

fn round_up_16(n: u32) -> u32 {
    if n == 0 {
        0
    } else {
        (n.saturating_add(15)) & !15
    }
}

fn classify_input_member(
    module: &naga::Module,
    field_name: &str,
    ty: naga::Handle<naga::Type>,
    annotation: Option<&InputFieldAnnotation>,
) -> Result<(UniformFieldKind, u32), ShaderAssemblyError> {
    let is_color = annotation.is_some_and(|a| a.is_color);
    let is_bool = annotation.is_some_and(|a| a.is_bool);
    match module.types[ty].inner {
        naga::TypeInner::Scalar(scalar) => match scalar.kind {
            naga::ScalarKind::Float if scalar.width == 4 => {
                if is_color {
                    return Err(ShaderAssemblyError(format!(
                        "Inputs field '{field_name}' is marked 'color' but has scalar f32 type (expected vec4<f32>)"
                    )));
                }
                Ok((UniformFieldKind::F32, 4))
            }
            naga::ScalarKind::Uint if scalar.width == 4 => {
                if is_color {
                    return Err(ShaderAssemblyError(format!(
                        "Inputs field '{field_name}' is marked 'color' but has type u32 (expected vec4<f32>)"
                    )));
                }
                if is_bool {
                    Ok((UniformFieldKind::Bool, 4))
                } else {
                    Ok((UniformFieldKind::U32, 4))
                }
            }
            naga::ScalarKind::Sint if scalar.width == 4 => {
                if is_color {
                    return Err(ShaderAssemblyError(format!(
                        "Inputs field '{field_name}' is marked 'color' but has type i32 (expected vec4<f32>)"
                    )));
                }
                Ok((UniformFieldKind::I32, 4))
            }
            naga::ScalarKind::Bool => Ok((UniformFieldKind::Bool, 4)),
            _ => Err(ShaderAssemblyError(format!(
                "Inputs field '{field_name}' uses unsupported scalar type {scalar:?}"
            ))),
        },
        naga::TypeInner::Vector { size, scalar } if scalar.kind == naga::ScalarKind::Float && scalar.width == 4 => {
            match size {
                naga::VectorSize::Bi => {
                    if is_color {
                        return Err(ShaderAssemblyError(format!(
                            "Inputs field '{field_name}' is marked 'color' but has type vec2<f32> (expected vec4<f32>)"
                        )));
                    }
                    Ok((UniformFieldKind::Vec2, 8))
                }
                naga::VectorSize::Tri => {
                    if is_color {
                        return Err(ShaderAssemblyError(format!(
                            "Inputs field '{field_name}' is marked 'color' but has type vec3<f32> (expected vec4<f32>)"
                        )));
                    }
                    Ok((UniformFieldKind::Vec3, 12))
                }
                naga::VectorSize::Quad => {
                    let kind = if is_color {
                        UniformFieldKind::Color
                    } else {
                        UniformFieldKind::Vec4
                    };
                    Ok((kind, 16))
                }
            }
        }
        ref other => Err(ShaderAssemblyError(format!(
            "Inputs field '{field_name}' has unsupported uniform type {other:?} (supported: f32, u32, i32, vec2<f32>, vec3<f32>, vec4<f32>)"
        ))),
    }
}

fn find_struct_type_by_name(module: &naga::Module, name: &str) -> Option<naga::Handle<naga::Type>> {
    module.types.iter().find_map(|(handle, ty)| {
        (ty.name.as_deref() == Some(name)
            && matches!(ty.inner, naga::TypeInner::Struct { .. }))
        .then_some(handle)
    })
}

fn expr_resolves_to_struct(
    module: &naga::Module,
    func_info: &naga::valid::FunctionInfo,
    expr: naga::Handle<naga::Expression>,
    target_struct: naga::Handle<naga::Type>,
) -> bool {
    match &func_info[expr].ty {
        naga::proc::TypeResolution::Handle(h) => {
            *h == target_struct
                || matches!(
                    module.types[*h].inner,
                    naga::TypeInner::Pointer { base, .. } if base == target_struct
                )
        }
        naga::proc::TypeResolution::Value(naga::TypeInner::Pointer { base, .. }) => {
            *base == target_struct
        }
        _ => false,
    }
}

fn collect_called_functions(
    block: &naga::Block,
    out: &mut Vec<naga::Handle<naga::Function>>,
) {
    for stmt in block.iter() {
        match stmt {
            naga::Statement::Block(inner) => collect_called_functions(inner, out),
            naga::Statement::If { accept, reject, .. } => {
                collect_called_functions(accept, out);
                collect_called_functions(reject, out);
            }
            naga::Statement::Switch { cases, .. } => {
                for case in cases {
                    collect_called_functions(&case.body, out);
                }
            }
            naga::Statement::Loop {
                body, continuing, ..
            } => {
                collect_called_functions(body, out);
                collect_called_functions(continuing, out);
            }
            naga::Statement::Call { function, .. } => {
                out.push(*function);
            }
            _ => {}
        }
    }
}

fn find_struct_member_index(
    module: &naga::Module,
    struct_handle: naga::Handle<naga::Type>,
    field_name: &str,
) -> Option<u32> {
    let naga::TypeInner::Struct { members, .. } = &module.types[struct_handle].inner else {
        return None;
    };
    members
        .iter()
        .position(|m| m.name.as_deref() == Some(field_name))
        .and_then(|idx| u32::try_from(idx).ok())
}

fn scan_function_reads(
    module: &naga::Module,
    function: &naga::Function,
    func_info: &naga::valid::FunctionInfo,
    nux_frame_ty: Option<naga::Handle<naga::Type>>,
    nux_paint_ty: Option<naga::Handle<naga::Type>>,
    nux_scene3d_ty: Option<(naga::Handle<naga::Type>, Option<u32>, Option<u32>)>,
    nux_frag3d_ty: Option<(naga::Handle<naga::Type>, Option<u32>)>,
    reads: &mut ShaderReadFlags,
) {
    for (_, expr) in function.expressions.iter() {
        if let naga::Expression::AccessIndex { base, index } = *expr {
            if let Some(frame_ty) = nux_frame_ty
                && expr_resolves_to_struct(module, func_info, base, frame_ty)
            {
                match index {
                    // time (0), dt (1)
                    0 | 1 => reads.uses_time = true,
                    // pointer_x (5), pointer_y (6), pointer_down (7)
                    5..=7 => reads.uses_pointer = true,
                    _ => {}
                }
            }
            if let Some(paint_ty) = nux_paint_ty
                && expr_resolves_to_struct(module, func_info, base, paint_ty)
            {
                match index {
                    // stroke_uv (2)
                    2 => reads.uses_stroke_uv = true,
                    // time (3)
                    3 => reads.uses_time = true,
                    // glyph_box (4), glyph_uv (5), glyph_index (6), index_in_line (9)
                    4 | 5 | 6 | 9 => reads.separate_glyphs = true,
                    _ => {}
                }
            }
            if let Some((scene3d_ty, time_idx, dt_idx)) = nux_scene3d_ty
                && expr_resolves_to_struct(module, func_info, base, scene3d_ty)
                && (time_idx == Some(index) || dt_idx == Some(index))
            {
                reads.uses_time = true;
            }
            if let Some((frag3d_ty, time_idx)) = nux_frag3d_ty
                && expr_resolves_to_struct(module, func_info, base, frag3d_ty)
                && time_idx == Some(index)
            {
                reads.uses_time = true;
            }
        }
    }
}

fn analyze_static_reads(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
    hook: ShaderHookKind,
    reachable_eps: Option<&BTreeSet<usize>>,
    passes: &[ShaderPassSpec],
) -> ShaderReadFlags {
    let mut reads = ShaderReadFlags::default();
    let ep_included = |ep_idx: usize| reachable_eps.is_none_or(|set| set.contains(&ep_idx));

    // Global texture usage from naga's validated entry-point global usage table.
    if hook != ShaderHookKind::Material3d {
        for (handle, gv) in module.global_variables.iter() {
            let Some(binding) = gv.binding else {
                continue;
            };
            let used = module
                .entry_points
                .iter()
                .enumerate()
                .any(|(ep_idx, _)| ep_included(ep_idx) && !info.get_entry_point(ep_idx)[handle].is_empty());
            if !used {
                continue;
            }
            if binding.group == 0 {
                match gv.name.as_deref() {
                    Some("nux_layer") => reads.uses_layer = true,
                    Some("nux_prev") => reads.uses_prev = true,
                    _ => {}
                }
            }
        }
    }

    let nux_frame_ty = find_struct_type_by_name(module, "NuxFrame");
    let nux_paint_ty = find_struct_type_by_name(module, "NuxPaint");
    let nux_scene3d_ty = find_struct_type_by_name(module, "NuxScene3d").map(|h| {
        (
            h,
            find_struct_member_index(module, h, "time"),
            find_struct_member_index(module, h, "dt"),
        )
    });
    let nux_frag3d_ty = find_struct_type_by_name(module, "NuxFrag3d")
        .map(|h| (h, find_struct_member_index(module, h, "time")));

    let mut worklist: Vec<naga::Handle<naga::Function>> = Vec::new();
    let mut visited: BTreeSet<usize> = BTreeSet::new();

    if hook == ShaderHookKind::Paint {
        // Analyze the user's `paint` function and its transitive callees directly
        // so the generated `fs_main` wrapper (which constructs `NuxPaint` from
        // `nux.time` and `nux_paint_meta`) does not falsely mark every field read.
        if let Some((paint_handle, _)) = module
            .functions
            .iter()
            .find(|(_, f)| f.name.as_deref() == Some("paint"))
        {
            worklist.push(paint_handle);
        }
    } else if hook == ShaderHookKind::Material3d {
        // Analyze the user's `fs_material` and optional `vs_material` functions
        // (and their transitive callees) directly so the generated `fs_main`
        // wrapper (which populates `NuxFrag3d.time = nux.time`) does not falsely
        // mark `uses_time = true` on static materials.
        for (handle, f) in module.functions.iter() {
            if matches!(f.name.as_deref(), Some("fs_material" | "vs_material")) {
                worklist.push(handle);
            }
        }
    } else {
        for (ep_idx, ep) in module.entry_points.iter().enumerate() {
            if !ep_included(ep_idx) {
                continue;
            }
            let ep_info = info.get_entry_point(ep_idx);
            scan_function_reads(
                module,
                &ep.function,
                ep_info,
                nux_frame_ty,
                None,
                None,
                None,
                &mut reads,
            );
            collect_called_functions(&ep.function.body, &mut worklist);
        }
    }

    while let Some(fn_handle) = worklist.pop() {
        if !visited.insert(fn_handle.index()) {
            continue;
        }
        let func = &module.functions[fn_handle];
        let fn_info = &info[fn_handle];
        scan_function_reads(
            module,
            func,
            fn_info,
            nux_frame_ty,
            nux_paint_ty,
            nux_scene3d_ty,
            nux_frag3d_ty,
            &mut reads,
        );
        collect_called_functions(&func.body, &mut worklist);
    }

    if hook == ShaderHookKind::LayerEffect {
        // Detect layer consumption across ALL reachable Group 0 sampled/image
        // globals (regardless of binding index or variable name) because
        // `shader_hook_runner.rs` binds `layer_canvas` to the first Group 0
        // sampled texture in sorted binding order. Declared multi-pass `@pass`
        // outputs and `nux_prev` are excluded only when `passes` is non-empty.
        let multipass_names: BTreeSet<String> = if passes.is_empty() {
            BTreeSet::new()
        } else {
            let mut set = BTreeSet::new();
            set.insert(NUX_PASS_INPUT_PREV.to_owned());
            for p in passes {
                set.insert(p.name.clone());
                set.insert(format!("{}_prev", p.name));
            }
            set
        };
        let used_group0_layer_candidates: Vec<naga::Handle<naga::GlobalVariable>> = module
            .global_variables
            .iter()
            .filter_map(|(handle, gv)| {
                let binding = gv.binding?;
                if binding.group != 0 {
                    return None;
                }
                if !matches!(module.types[gv.ty].inner, naga::TypeInner::Image { .. }) {
                    return None;
                }
                let used = module.entry_points.iter().enumerate().any(|(ep_idx, _)| {
                    ep_included(ep_idx) && !info.get_entry_point(ep_idx)[handle].is_empty()
                });
                if !used {
                    return None;
                }
                if let Some(name) = gv.name.as_deref()
                    && multipass_names.contains(name)
                {
                    return None;
                }
                Some(handle)
            })
            .collect();
        if used_group0_layer_candidates.is_empty() {
            // Proved via naga entry-point usage: no reachable entry point touches
            // ANY non-pass Group 0 texture at all.
            reads.supports_layer_subrect = true;
        } else if used_group0_layer_candidates.len() == 1 {
            let layer_gv = used_group0_layer_candidates[0];
            let gv = &module.global_variables[layer_gv];
            if gv.binding.is_some_and(|b| b.group == 0 && b.binding == 1)
                && gv.name.as_deref() == Some("nux_layer")
            {
                reads.supports_layer_subrect =
                    is_layer_subrect_safe(module, layer_gv, reachable_eps, &visited);
            }
        }
    }

    reads
}

/// Proves via validated `naga` IR that `_nux_layer_uv` (and `_nux_layer_grad` when
/// used) implement the exact canonical sub-rect scale+clamp math reading `NuxFrame`
/// bytes 64..96 at `@group(0) @binding(0)`, and that every reachable use of
/// `layer_gv` (`nux_layer`) is a coordinate-mapped `ImageSample` via `_nux_layer_uv`
/// (with no texel `offset`, no `gather`, no `textureLoad`, no `textureDimensions`,
/// and no pass-by-argument aliasing), so the runtime may back `nux_layer` with a
/// 64px-bucketed pooled canvas.
fn is_layer_subrect_safe(
    module: &naga::Module,
    layer_gv: naga::Handle<naga::GlobalVariable>,
    reachable_eps: Option<&BTreeSet<usize>>,
    visited_fns: &BTreeSet<usize>,
) -> bool {
    let Some((uv_fn, uv_func)) = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("_nux_layer_uv"))
    else {
        return false;
    };

    // Locate the `@group(0) @binding(0)` uniform `NuxFrame` global and verify its
    // exact byte offsets for `_nux_layer_uv_scale_min` (64, vec4<f32>) and
    // `_nux_layer_uv_max` (80, vec4<f32>).
    let is_vec_f32 = |ty: naga::Handle<naga::Type>, size: naga::VectorSize| {
        matches!(
            module.types[ty].inner,
            naga::TypeInner::Vector {
                size: s,
                scalar: naga::Scalar::F32
            } if s == size
        )
    };
    let Some((nux_gv, nux_frame_ty)) = module.global_variables.iter().find_map(|(h, gv)| {
        let b = gv.binding?;
        (b.group == 0
            && b.binding == 0
            && gv.space == naga::AddressSpace::Uniform
            && module.types[gv.ty].name.as_deref() == Some("NuxFrame"))
        .then_some((h, gv.ty))
    }) else {
        return false;
    };
    let naga::TypeInner::Struct { members, span } = &module.types[nux_frame_ty].inner else {
        return false;
    };
    if *span < 96 {
        return false;
    }
    let Some(scale_min_idx) = members.iter().position(|m| {
        m.name.as_deref() == Some("_nux_layer_uv_scale_min")
            && m.offset == 64
            && is_vec_f32(m.ty, naga::VectorSize::Quad)
    }) else {
        return false;
    };
    let Some(max_idx) = members.iter().position(|m| {
        m.name.as_deref() == Some("_nux_layer_uv_max")
            && m.offset == 80
            && is_vec_f32(m.ty, naga::VectorSize::Quad)
    }) else {
        return false;
    };
    let (Ok(scale_min_idx), Ok(max_idx)) = (u32::try_from(scale_min_idx), u32::try_from(max_idx))
    else {
        return false;
    };

    fn pure_single_return(block: &naga::Block) -> Option<naga::Handle<naga::Expression>> {
        let mut ret = None;
        for stmt in block.iter() {
            if ret.is_some() {
                return None;
            }
            match stmt {
                naga::Statement::Emit(_) => {}
                naga::Statement::Return { value: Some(v) } => ret = Some(*v),
                _ => return None,
            }
        }
        ret
    }

    fn is_zero_scalar_f32(
        module: &naga::Module,
        arena: &naga::Arena<naga::Expression>,
        expr: naga::Handle<naga::Expression>,
    ) -> bool {
        match arena[expr] {
            naga::Expression::Literal(naga::Literal::F32(v)) => v == 0.0,
            naga::Expression::ZeroValue(ty) => {
                matches!(module.types[ty].inner, naga::TypeInner::Scalar(naga::Scalar::F32))
            }
            naga::Expression::Constant(ch) => {
                is_zero_scalar_f32(module, &module.global_expressions, module.constants[ch].init)
            }
            _ => false,
        }
    }

    fn is_zero_vec2_f32(
        module: &naga::Module,
        arena: &naga::Arena<naga::Expression>,
        expr: naga::Handle<naga::Expression>,
    ) -> bool {
        match &arena[expr] {
            naga::Expression::ZeroValue(ty) => matches!(
                module.types[*ty].inner,
                naga::TypeInner::Vector {
                    size: naga::VectorSize::Bi,
                    scalar: naga::Scalar::F32
                }
            ),
            naga::Expression::Splat {
                size: naga::VectorSize::Bi,
                value,
            } => is_zero_scalar_f32(module, arena, *value),
            naga::Expression::Compose { ty, components } => {
                matches!(
                    module.types[*ty].inner,
                    naga::TypeInner::Vector {
                        size: naga::VectorSize::Bi,
                        scalar: naga::Scalar::F32
                    }
                ) && components.len() == 2
                    && components
                        .iter()
                        .all(|&c| is_zero_scalar_f32(module, arena, c))
            }
            naga::Expression::Constant(ch) => {
                is_zero_vec2_f32(module, &module.global_expressions, module.constants[*ch].init)
            }
            _ => false,
        }
    }

    fn is_frame_field_load(
        func: &naga::Function,
        expr: naga::Handle<naga::Expression>,
        nux_gv: naga::Handle<naga::GlobalVariable>,
        field_idx: u32,
    ) -> bool {
        match func.expressions[expr] {
            naga::Expression::Load { pointer } => {
                matches!(
                    func.expressions[pointer],
                    naga::Expression::AccessIndex { base, index }
                        if index == field_idx
                            && matches!(func.expressions[base], naga::Expression::GlobalVariable(gv) if gv == nux_gv)
                )
            }
            naga::Expression::AccessIndex { base, index } if index == field_idx => {
                matches!(
                    func.expressions[base],
                    naga::Expression::Load { pointer }
                        if matches!(func.expressions[pointer], naga::Expression::GlobalVariable(gv) if gv == nux_gv)
                )
            }
            _ => false,
        }
    }

    fn is_frame_vec2_swizzle(
        func: &naga::Function,
        expr: naga::Handle<naga::Expression>,
        nux_gv: naga::Handle<naga::GlobalVariable>,
        field_idx: u32,
        c0: naga::SwizzleComponent,
        c1: naga::SwizzleComponent,
    ) -> bool {
        matches!(
            func.expressions[expr],
            naga::Expression::Swizzle {
                size: naga::VectorSize::Bi,
                vector,
                pattern,
            } if pattern[0] == c0
                && pattern[1] == c1
                && is_frame_field_load(func, vector, nux_gv, field_idx)
        )
    }

    fn is_positive_scale_guard(
        module: &naga::Module,
        func: &naga::Function,
        expr: naga::Handle<naga::Expression>,
        nux_gv: naga::Handle<naga::GlobalVariable>,
        scale_min_idx: u32,
    ) -> bool {
        let naga::Expression::Relational {
            fun: naga::RelationalFunction::All,
            argument,
        } = func.expressions[expr]
        else {
            return false;
        };
        let naga::Expression::Binary {
            op: naga::BinaryOperator::Greater,
            left,
            right,
        } = func.expressions[argument]
        else {
            return false;
        };
        is_frame_vec2_swizzle(
            func,
            left,
            nux_gv,
            scale_min_idx,
            naga::SwizzleComponent::X,
            naga::SwizzleComponent::Y,
        ) && is_zero_vec2_f32(module, &func.expressions, right)
    }

    fn is_arg0_times_scale(
        func: &naga::Function,
        expr: naga::Handle<naga::Expression>,
        nux_gv: naga::Handle<naga::GlobalVariable>,
        scale_min_idx: u32,
    ) -> bool {
        let naga::Expression::Binary {
            op: naga::BinaryOperator::Multiply,
            left,
            right,
        } = func.expressions[expr]
        else {
            return false;
        };
        let is_arg0 = |h| matches!(func.expressions[h], naga::Expression::FunctionArgument(0));
        let is_scale = |h| {
            is_frame_vec2_swizzle(
                func,
                h,
                nux_gv,
                scale_min_idx,
                naga::SwizzleComponent::X,
                naga::SwizzleComponent::Y,
            )
        };
        (is_arg0(left) && is_scale(right)) || (is_scale(left) && is_arg0(right))
    }

    // Structurally prove `_nux_layer_uv(uv: vec2<f32>) -> vec2<f32>` computes:
    // `select(uv, clamp(uv * nux._nux_layer_uv_scale_min.xy, nux._nux_layer_uv_scale_min.zw, nux._nux_layer_uv_max.xy), all(nux._nux_layer_uv_scale_min.xy > vec2<f32>(0.0)))`.
    let uv_helper_valid = uv_func.arguments.len() == 1
        && is_vec_f32(uv_func.arguments[0].ty, naga::VectorSize::Bi)
        && uv_func
            .result
            .as_ref()
            .is_some_and(|r| is_vec_f32(r.ty, naga::VectorSize::Bi))
        && uv_func.local_variables.is_empty()
        && pure_single_return(&uv_func.body).is_some_and(|ret| {
            let naga::Expression::Select {
                condition,
                accept,
                reject,
            } = uv_func.expressions[ret]
            else {
                return false;
            };
            if !matches!(uv_func.expressions[reject], naga::Expression::FunctionArgument(0)) {
                return false;
            }
            if !is_positive_scale_guard(module, uv_func, condition, nux_gv, scale_min_idx) {
                return false;
            }
            let naga::Expression::Math {
                fun: naga::MathFunction::Clamp,
                arg,
                arg1: Some(lo),
                arg2: Some(hi),
                arg3: None,
            } = uv_func.expressions[accept]
            else {
                return false;
            };
            is_arg0_times_scale(uv_func, arg, nux_gv, scale_min_idx)
                && is_frame_vec2_swizzle(
                    uv_func,
                    lo,
                    nux_gv,
                    scale_min_idx,
                    naga::SwizzleComponent::Z,
                    naga::SwizzleComponent::W,
                )
                && is_frame_vec2_swizzle(
                    uv_func,
                    hi,
                    nux_gv,
                    max_idx,
                    naga::SwizzleComponent::X,
                    naga::SwizzleComponent::Y,
                )
        });
    if !uv_helper_valid {
        return false;
    }

    // Structurally prove `_nux_layer_grad(d: vec2<f32>) -> vec2<f32>` (when present)
    // computes `select(d, d * nux._nux_layer_uv_scale_min.xy, all(nux._nux_layer_uv_scale_min.xy > vec2<f32>(0.0)))`.
    let grad_fn = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("_nux_layer_grad"))
        .and_then(|(h, grad_func)| {
            let valid = grad_func.arguments.len() == 1
                && is_vec_f32(grad_func.arguments[0].ty, naga::VectorSize::Bi)
                && grad_func
                    .result
                    .as_ref()
                    .is_some_and(|r| is_vec_f32(r.ty, naga::VectorSize::Bi))
                && grad_func.local_variables.is_empty()
                && pure_single_return(&grad_func.body).is_some_and(|ret| {
                    let naga::Expression::Select {
                        condition,
                        accept,
                        reject,
                    } = grad_func.expressions[ret]
                    else {
                        return false;
                    };
                    matches!(grad_func.expressions[reject], naga::Expression::FunctionArgument(0))
                        && is_positive_scale_guard(
                            module,
                            grad_func,
                            condition,
                            nux_gv,
                            scale_min_idx,
                        )
                        && is_arg0_times_scale(grad_func, accept, nux_gv, scale_min_idx)
                });
            valid.then_some(h)
        });

    fn expr_mentions_any(
        expr: &naga::Expression,
        targets: &BTreeSet<naga::Handle<naga::Expression>>,
    ) -> bool {
        let has = |h: naga::Handle<naga::Expression>| targets.contains(&h);
        match expr {
            naga::Expression::Compose { components, .. } => components.iter().any(|&c| has(c)),
            naga::Expression::Access { base, index } => has(*base) || has(*index),
            naga::Expression::AccessIndex { base, .. }
            | naga::Expression::Splat { value: base, .. }
            | naga::Expression::Swizzle { vector: base, .. }
            | naga::Expression::Load { pointer: base }
            | naga::Expression::Unary { expr: base, .. }
            | naga::Expression::As { expr: base, .. }
            | naga::Expression::Relational { argument: base, .. }
            | naga::Expression::Derivative { expr: base, .. }
            | naga::Expression::ArrayLength(base) => has(*base),
            naga::Expression::ImageSample {
                image,
                sampler,
                coordinate,
                array_index,
                offset,
                level,
                depth_ref,
                ..
            } => {
                has(*image)
                    || has(*sampler)
                    || has(*coordinate)
                    || array_index.is_some_and(has)
                    || offset.is_some_and(has)
                    || depth_ref.is_some_and(has)
                    || match level {
                        naga::SampleLevel::Exact(e) | naga::SampleLevel::Bias(e) => has(*e),
                        naga::SampleLevel::Gradient { x, y } => has(*x) || has(*y),
                        _ => false,
                    }
            }
            naga::Expression::ImageLoad {
                image,
                coordinate,
                array_index,
                sample,
                level,
            } => {
                has(*image)
                    || has(*coordinate)
                    || array_index.is_some_and(has)
                    || sample.is_some_and(has)
                    || level.is_some_and(has)
            }
            naga::Expression::ImageQuery { image, query } => {
                has(*image)
                    || match query {
                        naga::ImageQuery::Size { level } => level.is_some_and(has),
                        _ => false,
                    }
            }
            naga::Expression::Binary { left, right, .. } => has(*left) || has(*right),
            naga::Expression::Select {
                condition,
                accept,
                reject,
            } => has(*condition) || has(*accept) || has(*reject),
            naga::Expression::Math {
                arg,
                arg1,
                arg2,
                arg3,
                ..
            } => {
                has(*arg)
                    || arg1.is_some_and(has)
                    || arg2.is_some_and(has)
                    || arg3.is_some_and(has)
            }
            _ => false,
        }
    }

    fn block_uses_layer_handle(
        block: &naga::Block,
        targets: &BTreeSet<naga::Handle<naga::Expression>>,
    ) -> bool {
        for stmt in block.iter() {
            match stmt {
                naga::Statement::Block(b) => {
                    if block_uses_layer_handle(b, targets) {
                        return true;
                    }
                }
                naga::Statement::If {
                    condition,
                    accept,
                    reject,
                } => {
                    if targets.contains(condition)
                        || block_uses_layer_handle(accept, targets)
                        || block_uses_layer_handle(reject, targets)
                    {
                        return true;
                    }
                }
                naga::Statement::Switch { selector, cases } => {
                    if targets.contains(selector)
                        || cases
                            .iter()
                            .any(|c| block_uses_layer_handle(&c.body, targets))
                    {
                        return true;
                    }
                }
                naga::Statement::Loop {
                    body,
                    continuing,
                    break_if,
                } => {
                    if break_if.is_some_and(|e| targets.contains(&e))
                        || block_uses_layer_handle(body, targets)
                        || block_uses_layer_handle(continuing, targets)
                    {
                        return true;
                    }
                }
                naga::Statement::Call { arguments, .. } => {
                    if arguments.iter().any(|a| targets.contains(a)) {
                        return true;
                    }
                }
                naga::Statement::Store { pointer, value } => {
                    if targets.contains(pointer) || targets.contains(value) {
                        return true;
                    }
                }
                naga::Statement::ImageStore {
                    image,
                    coordinate,
                    array_index,
                    value,
                } => {
                    if targets.contains(image)
                        || targets.contains(coordinate)
                        || array_index.is_some_and(|a| targets.contains(&a))
                        || targets.contains(value)
                    {
                        return true;
                    }
                }
                naga::Statement::Return { value: Some(v) } if targets.contains(v) => {
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    let check_function = |func: &naga::Function, saw_sample: &mut bool| -> bool {
        let layer_exprs: BTreeSet<naga::Handle<naga::Expression>> = func
            .expressions
            .iter()
            .filter_map(|(h, e)| {
                matches!(*e, naga::Expression::GlobalVariable(gv) if gv == layer_gv).then_some(h)
            })
            .collect();
        if layer_exprs.is_empty() {
            return true;
        }
        if block_uses_layer_handle(&func.body, &layer_exprs) {
            return false;
        }
        for (_, expr) in func.expressions.iter() {
            if let naga::Expression::ImageSample {
                image,
                sampler,
                gather,
                coordinate,
                array_index,
                offset,
                level,
                depth_ref,
                ..
            } = expr
                && layer_exprs.contains(image)
            {
                if layer_exprs.contains(sampler)
                    || layer_exprs.contains(coordinate)
                    || gather.is_some()
                    || array_index.is_some()
                    || offset.is_some()
                    || depth_ref.is_some()
                {
                    return false;
                }
                if !matches!(func.expressions[*coordinate], naga::Expression::CallResult(f) if f == uv_fn)
                {
                    return false;
                }
                match level {
                    naga::SampleLevel::Auto
                    | naga::SampleLevel::Zero
                    | naga::SampleLevel::Exact(_)
                    | naga::SampleLevel::Bias(_) => {}
                    naga::SampleLevel::Gradient { x, y } => {
                        let Some(gf) = grad_fn else {
                            return false;
                        };
                        if !matches!(func.expressions[*x], naga::Expression::CallResult(f) if f == gf)
                            || !matches!(func.expressions[*y], naga::Expression::CallResult(f) if f == gf)
                        {
                            return false;
                        }
                    }
                }
                *saw_sample = true;
                continue;
            }
            if expr_mentions_any(expr, &layer_exprs) {
                return false;
            }
        }
        true
    };

    let ep_included = |ep_idx: usize| reachable_eps.is_none_or(|set| set.contains(&ep_idx));
    let mut saw_sample = false;
    for (ep_idx, ep) in module.entry_points.iter().enumerate() {
        if !ep_included(ep_idx) {
            continue;
        }
        if !check_function(&ep.function, &mut saw_sample) {
            return false;
        }
    }
    for (fn_handle, func) in module.functions.iter() {
        if !visited_fns.contains(&fn_handle.index()) {
            continue;
        }
        if !check_function(func, &mut saw_sample) {
            return false;
        }
    }
    saw_sample
}

/// Conservatively proves whether `fs_material` unconditionally returns an unlit
/// `NuxMaterialOut` constructed via `nux_unlit(...)` (never overwriting `.unlit`).
fn is_material3d_statically_unlit(module: &naga::Module) -> bool {
    let Some((_, fs_mat)) = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("fs_material"))
    else {
        return false;
    };
    let Some((unlit_fn, _)) = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("nux_unlit"))
    else {
        return false;
    };
    let unlit_field_idx = find_struct_type_by_name(module, "NuxMaterialOut")
        .and_then(|ty| find_struct_member_index(module, ty, "unlit"));

    let mut unlit_call_results: BTreeSet<naga::Handle<naga::Expression>> = BTreeSet::new();
    let mut local_assigned_unlit: BTreeSet<naga::Handle<naga::LocalVariable>> = BTreeSet::new();
    let mut local_tainted: BTreeSet<naga::Handle<naga::LocalVariable>> = BTreeSet::new();
    let mut return_exprs: Vec<naga::Handle<naga::Expression>> = Vec::new();

    fn root_local(
        func: &naga::Function,
        mut expr: naga::Handle<naga::Expression>,
    ) -> Option<(naga::Handle<naga::LocalVariable>, Option<u32>)> {
        let mut first_field: Option<u32> = None;
        loop {
            match func.expressions[expr] {
                naga::Expression::LocalVariable(lv) => return Some((lv, first_field)),
                naga::Expression::AccessIndex { base, index } => {
                    first_field = Some(index);
                    expr = base;
                }
                naga::Expression::Access { base, .. } => {
                    first_field = Some(u32::MAX);
                    expr = base;
                }
                _ => return None,
            }
        }
    }

    fn walk_block(
        block: &naga::Block,
        func: &naga::Function,
        unlit_fn: naga::Handle<naga::Function>,
        unlit_field_idx: Option<u32>,
        unlit_call_results: &mut BTreeSet<naga::Handle<naga::Expression>>,
        local_assigned_unlit: &mut BTreeSet<naga::Handle<naga::LocalVariable>>,
        local_tainted: &mut BTreeSet<naga::Handle<naga::LocalVariable>>,
        return_exprs: &mut Vec<naga::Handle<naga::Expression>>,
    ) {
        for stmt in block.iter() {
            match stmt {
                naga::Statement::Block(inner) => walk_block(
                    inner,
                    func,
                    unlit_fn,
                    unlit_field_idx,
                    unlit_call_results,
                    local_assigned_unlit,
                    local_tainted,
                    return_exprs,
                ),
                naga::Statement::If { accept, reject, .. } => {
                    walk_block(
                        accept,
                        func,
                        unlit_fn,
                        unlit_field_idx,
                        unlit_call_results,
                        local_assigned_unlit,
                        local_tainted,
                        return_exprs,
                    );
                    walk_block(
                        reject,
                        func,
                        unlit_fn,
                        unlit_field_idx,
                        unlit_call_results,
                        local_assigned_unlit,
                        local_tainted,
                        return_exprs,
                    );
                }
                naga::Statement::Switch { cases, .. } => {
                    for case in cases {
                        walk_block(
                            &case.body,
                            func,
                            unlit_fn,
                            unlit_field_idx,
                            unlit_call_results,
                            local_assigned_unlit,
                            local_tainted,
                            return_exprs,
                        );
                    }
                }
                naga::Statement::Loop {
                    body, continuing, ..
                } => {
                    walk_block(
                        body,
                        func,
                        unlit_fn,
                        unlit_field_idx,
                        unlit_call_results,
                        local_assigned_unlit,
                        local_tainted,
                        return_exprs,
                    );
                    walk_block(
                        continuing,
                        func,
                        unlit_fn,
                        unlit_field_idx,
                        unlit_call_results,
                        local_assigned_unlit,
                        local_tainted,
                        return_exprs,
                    );
                }
                naga::Statement::Call {
                    function,
                    arguments,
                    result,
                } => {
                    if *function == unlit_fn
                        && let Some(res) = result
                    {
                        unlit_call_results.insert(*res);
                    }
                    // Any local whose pointer is passed to a callee could be mutated.
                    for &arg in arguments {
                        if let Some((lv, _)) = root_local(func, arg) {
                            local_tainted.insert(lv);
                        }
                    }
                }
                naga::Statement::Store { pointer, value } => {
                    if let Some((lv, field_idx)) = root_local(func, *pointer) {
                        match field_idx {
                            None => {
                                if unlit_call_results.contains(value) {
                                    local_assigned_unlit.insert(lv);
                                } else {
                                    local_tainted.insert(lv);
                                }
                            }
                            Some(idx) => {
                                if Some(idx) == unlit_field_idx || idx == u32::MAX {
                                    local_tainted.insert(lv);
                                }
                            }
                        }
                    }
                }
                naga::Statement::Return { value: Some(expr) } => {
                    return_exprs.push(*expr);
                }
                _ => {}
            }
        }
    }

    walk_block(
        &fs_mat.body,
        fs_mat,
        unlit_fn,
        unlit_field_idx,
        &mut unlit_call_results,
        &mut local_assigned_unlit,
        &mut local_tainted,
        &mut return_exprs,
    );

    if return_exprs.is_empty() {
        return false;
    }

    return_exprs.iter().all(|&ret_expr| {
        if unlit_call_results.contains(&ret_expr) {
            return true;
        }
        if let naga::Expression::Load { pointer } = fs_mat.expressions[ret_expr]
            && let naga::Expression::LocalVariable(lv) = fs_mat.expressions[pointer]
        {
            return local_assigned_unlit.contains(&lv) && !local_tainted.contains(&lv);
        }
        false
    })
}

/// Checks if authored `Material3D` functions (`fs_material`/`vs_material` and their callees)
/// directly sample `nux_shadow_tex` or access `nux.shadow_view_proj` / `nux.shadow_params`.
fn material3d_user_reads_shadow(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
) -> bool {
    let shadow_tex_gv = module
        .global_variables
        .iter()
        .find(|(_, gv)| gv.name.as_deref() == Some("nux_shadow_tex"))
        .map(|(h, _)| h);
    let scene3d_shadow_indices = find_struct_type_by_name(module, "NuxScene3d").map(|h| {
        (
            h,
            find_struct_member_index(module, h, "shadow_view_proj"),
            find_struct_member_index(module, h, "shadow_params"),
        )
    });

    let mut worklist: Vec<naga::Handle<naga::Function>> = module
        .functions
        .iter()
        .filter(|(_, f)| matches!(f.name.as_deref(), Some("fs_material" | "vs_material")))
        .map(|(h, _)| h)
        .collect();
    let mut visited = BTreeSet::new();

    while let Some(fn_handle) = worklist.pop() {
        if !visited.insert(fn_handle.index()) {
            continue;
        }
        let fn_info = &info[fn_handle];
        if let Some(gv) = shadow_tex_gv
            && !fn_info[gv].is_empty()
        {
            return true;
        }
        let func = &module.functions[fn_handle];
        if let Some((scene3d_ty, svp_idx, sp_idx)) = scene3d_shadow_indices {
            for (_, expr) in func.expressions.iter() {
                if let naga::Expression::AccessIndex { base, index } = *expr
                    && expr_resolves_to_struct(module, fn_info, base, scene3d_ty)
                    && (svp_idx == Some(index) || sp_idx == Some(index))
                {
                    return true;
                }
            }
        }
        collect_called_functions(&func.body, &mut worklist);
    }
    false
}

/// Checks that no sampler global variable is paired with more than one texture across
/// the module (required by WebGL2's 1:1 combined texture-sampler lowering), returning
/// an actionable multi-pass diagnostic naming the dedicated sampler variables.
fn validate_distinct_multipass_samplers(
    module: &naga::Module,
) -> Result<(), ShaderAssemblyError> {
    fn resolve_global_var(
        func: &naga::Function,
        expr: naga::Handle<naga::Expression>,
    ) -> Option<naga::Handle<naga::GlobalVariable>> {
        match func.expressions[expr] {
            naga::Expression::GlobalVariable(gv) => Some(gv),
            naga::Expression::Load { pointer } => resolve_global_var(func, pointer),
            _ => None,
        }
    }

    let mut sampler_to_tex: BTreeMap<
        naga::Handle<naga::GlobalVariable>,
        naga::Handle<naga::GlobalVariable>,
    > = BTreeMap::new();

    let all_funcs = module
        .entry_points
        .iter()
        .map(|ep| &ep.function)
        .chain(module.functions.iter().map(|(_, f)| f));

    for func in all_funcs {
        for (_, expr) in func.expressions.iter() {
            let naga::Expression::ImageSample { image, sampler, .. } = *expr else {
                continue;
            };
            let (Some(tex_gv), Some(samp_gv)) = (
                resolve_global_var(func, image),
                resolve_global_var(func, sampler),
            ) else {
                continue;
            };
            if let Some(&prev_tex) = sampler_to_tex.get(&samp_gv)
                && prev_tex != tex_gv
            {
                let samp_name = module.global_variables[samp_gv]
                    .name
                    .as_deref()
                    .unwrap_or("sampler");
                let tex_a = module.global_variables[prev_tex]
                    .name
                    .as_deref()
                    .unwrap_or("texture_a");
                let tex_b = module.global_variables[tex_gv]
                    .name
                    .as_deref()
                    .unwrap_or("texture_b");
                return Err(ShaderAssemblyError(format!(
                    "multi-pass shader samples both '{tex_a}' and '{tex_b}' with '{samp_name}'; WebGL2 requires a dedicated sampler per texture (use 'nux_layer_sampler' or 'nux_sampler' for 'nux_layer', 'nux_prev_sampler' for 'nux_prev', '<pass>_sampler' for each '@pass' texture, and '<pass>_prev_sampler' for each '<pass>.prev' feedback texture)"
                )));
            }
            sampler_to_tex.insert(samp_gv, tex_gv);
        }
    }
    Ok(())
}

/// Reflect `struct Inputs`, user textures, multi-pass `@pass` stages, and static
/// read flags from a validated `naga::Module` assembled by `prepare_hook_wgsl`.
pub(crate) fn reflect_shader_interface(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
    hook: ShaderHookKind,
    geometry: ShaderGeometryKind,
    has_inputs_struct: bool,
    annotations: &BTreeMap<String, InputFieldAnnotation>,
    declared_passes: &[ShaderPassSpec],
    material_directive: ParsedMaterial3dDirective,
) -> Result<ShaderInterface, ShaderAssemblyError> {
    let mut layouter = Layouter::default();
    layouter
        .update(module.to_ctx())
        .map_err(|err| ShaderAssemblyError(format!("WGSL layout calculation failed: {err}")))?;

    let mut fields = Vec::new();
    let mut ubo_size = 0u32;
    let mut inputs_struct_handle: Option<naga::Handle<naga::Type>> = None;

    if has_inputs_struct {
        let inputs_gv = module
            .global_variables
            .iter()
            .find(|(_, gv)| {
                gv.space == naga::AddressSpace::Uniform
                    && gv
                        .binding
                        .is_some_and(|b| b.group == 1 && b.binding == 0)
            })
            .ok_or_else(|| {
                ShaderAssemblyError(
                    "WGSL declared 'struct Inputs' without @group(1) @binding(0) uniform binding"
                        .into(),
                )
            })?;

        let struct_ty_handle = inputs_gv.1.ty;
        inputs_struct_handle = Some(struct_ty_handle);
        let naga::TypeInner::Struct { members, span } = &module.types[struct_ty_handle].inner else {
            return Err(ShaderAssemblyError(
                "@group(1) @binding(0) uniform must be 'struct Inputs'".into(),
            ));
        };

        ubo_size = round_up_16(*span);
        if ubo_size > MAX_INPUTS_UBO_BYTES {
            return Err(ShaderAssemblyError(format!(
                "Inputs uniform size {ubo_size} bytes exceeds the {MAX_INPUTS_UBO_BYTES}-byte limit"
            )));
        }

        let mut seen_names = BTreeSet::new();
        for member in members {
            let name = member.name.clone().ok_or_else(|| {
                ShaderAssemblyError("Inputs struct member is missing a name".into())
            })?;
            if name.starts_with("nux_") {
                return Err(ShaderAssemblyError(format!(
                    "Inputs field '{name}' uses reserved prefix 'nux_'"
                )));
            }
            if !seen_names.insert(name.clone()) {
                return Err(ShaderAssemblyError(format!(
                    "Inputs declares duplicate field '{name}'"
                )));
            }
            let ann = annotations.get(&name);
            let (kind, byte_size) = classify_input_member(module, &name, member.ty, ann)?;
            let default = ann.and_then(|a| a.default);
            let range = ann.and_then(|a| a.range);

            if let (Some(def), Some((lo, hi))) = (default, range) {
                let count = kind.component_count();
                for (c, &val) in def.iter().take(count).enumerate() {
                    if val < lo || val > hi {
                        return Err(ShaderAssemblyError(format!(
                            "Inputs field '{name}' default component {c} ({val}) is outside range {lo}..{hi}"
                        )));
                    }
                }
            }

            fields.push(UniformField {
                name,
                kind,
                byte_offset: member.offset,
                byte_size,
                default,
                range,
            });
        }

        // Verify no dangling annotations referenced nonexistent fields.
        for annotated_name in annotations.keys() {
            if !seen_names.contains(annotated_name) {
                return Err(ShaderAssemblyError(format!(
                    "Inputs annotation refers to unknown field '{annotated_name}'"
                )));
            }
        }
    }

    // Collect user-declared sampled textures in Group 1 (bindings 1..=7;
    // paired auto-injected samplers live at bindings 9..=15 and are skipped).
    // Reject any resource bindings outside the hook Group 0 / Group 1 contract.
    let mut textures = Vec::new();
    for (handle, gv) in module.global_variables.iter() {
        let Some(binding) = gv.binding else {
            continue;
        };
        if binding.group == 0 {
            continue;
        }
        if binding.group != 1 {
            return Err(ShaderAssemblyError(format!(
                "declarative shader hook binding @group({}) @binding({}) is outside supported groups 0 and 1",
                binding.group, binding.binding
            )));
        }
        if binding.binding == 0 {
            if gv.space != naga::AddressSpace::Uniform
                || inputs_struct_handle.is_none_or(|expected| gv.ty != expected)
            {
                return Err(ShaderAssemblyError(
                    "Group 1 binding 0 is reserved for `var<uniform> input: Inputs`".into(),
                ));
            }
            continue;
        }
        let max_g1_tex_binding = if hook == ShaderHookKind::Material3d {
            4
        } else {
            7
        };
        let max_g1_samp_binding = max_g1_tex_binding + 8;
        if matches!(module.types[gv.ty].inner, naga::TypeInner::Sampler { .. }) {
            if !(9..=max_g1_samp_binding).contains(&binding.binding) {
                return Err(ShaderAssemblyError(format!(
                    "Group 1 sampler binding {} is outside reserved paired sampler slots 9..={max_g1_samp_binding}",
                    binding.binding
                )));
            }
            continue;
        }
        if !(1..=max_g1_tex_binding).contains(&binding.binding) {
            return Err(ShaderAssemblyError(format!(
                "Group 1 texture binding {} must be in 1..={max_g1_tex_binding} (slots 9..={max_g1_samp_binding} are reserved for paired samplers)",
                binding.binding
            )));
        }
        let naga::TypeInner::Image {
            dim: naga::ImageDimension::D2,
            arrayed: false,
            class:
                naga::ImageClass::Sampled {
                    kind: naga::ScalarKind::Float,
                    multi: false,
                },
        } = module.types[gv.ty].inner
        else {
            return Err(ShaderAssemblyError(format!(
                "Group 1 binding {} must be a non-multisampled 2D float sampled texture (texture_2d<f32>)",
                binding.binding
            )));
        };
        let name = gv.name.clone().ok_or_else(|| {
            ShaderAssemblyError(format!(
                "Group 1 binding {} texture is missing a name",
                binding.binding
            ))
        })?;
        if name.starts_with("nux_") {
            return Err(ShaderAssemblyError(format!(
                "texture '{name}' uses reserved prefix 'nux_'"
            )));
        }
        let group = u8::try_from(binding.group).map_err(|_| {
            ShaderAssemblyError(format!("texture group {} exceeds u8", binding.group))
        })?;
        let slot = u8::try_from(binding.binding).map_err(|_| {
            ShaderAssemblyError(format!("texture binding {} exceeds u8", binding.binding))
        })?;
        let sampled = module
            .entry_points
            .iter()
            .enumerate()
            .any(|(ep_idx, _)| !info.get_entry_point(ep_idx)[handle].is_empty());
        textures.push(TextureSlot {
            name,
            group,
            binding: slot,
            sampled,
        });
    }
    textures.sort_by_key(|t| (t.group, t.binding));

    if fields.len() > u8::MAX as usize {
        return Err(ShaderAssemblyError(
            "Inputs struct exceeds 255 fields".into(),
        ));
    }
    if textures.len() > u8::MAX as usize {
        return Err(ShaderAssemblyError(
            "shader exceeds 255 user texture bindings".into(),
        ));
    }

    let (passes, reachable_eps, has_multipass_feedback) = if declared_passes.is_empty() {
        (Vec::new(), None, false)
    } else {
        validate_multipass_dag(declared_passes)?;
        validate_distinct_multipass_samplers(module)?;

        let pass_names: BTreeSet<&str> = declared_passes.iter().map(|p| p.name.as_str()).collect();
        let mut feedback_var_to_token: BTreeMap<String, String> = BTreeMap::new();
        for pass in declared_passes {
            for read in &pass.reads {
                if let Some(target) = parse_pass_prev_read(read) {
                    let var_name = format!("{target}_prev");
                    if pass_names.contains(var_name.as_str()) {
                        return Err(ShaderAssemblyError(format!(
                            "@pass '{target}' temporal feedback variable '{var_name}' collides with @pass '{var_name}'"
                        )));
                    }
                    feedback_var_to_token.insert(var_name, read.clone());
                }
            }
        }

        // Map every Group 0 sampled 2D float texture global to its handle and WGSL binding index.
        let mut group0_textures: BTreeMap<String, (naga::Handle<naga::GlobalVariable>, u32)> =
            BTreeMap::new();
        for (handle, gv) in module.global_variables.iter() {
            let Some(binding) = gv.binding else {
                continue;
            };
            if binding.group != 0 {
                continue;
            }
            if matches!(
                module.types[gv.ty].inner,
                naga::TypeInner::Image {
                    dim: naga::ImageDimension::D2,
                    arrayed: false,
                    class: naga::ImageClass::Sampled {
                        kind: naga::ScalarKind::Float,
                        multi: false,
                    },
                }
            ) && let Some(name) = gv.name.as_ref()
            {
                group0_textures.insert(name.clone(), (handle, binding.binding));
            }
        }

        let resolve_group0_read_token = |tex_name: &str| -> String {
            if tex_name == NUX_PASS_INPUT_LAYER || tex_name == NUX_PASS_INPUT_PREV {
                return tex_name.to_owned();
            }
            if let Some(tok) = feedback_var_to_token.get(tex_name) {
                return tok.clone();
            }
            if pass_names.contains(tex_name) {
                return tex_name.to_owned();
            }
            if let Some(base) = tex_name.strip_suffix("_prev")
                && pass_names.contains(base)
            {
                return format!("{base}{NUX_PASS_PREV_SUFFIX}");
            }
            tex_name.to_owned()
        };

        let mut resolved_passes = Vec::with_capacity(declared_passes.len());
        let mut pass_ep_pairs: Vec<(usize, usize)> = Vec::with_capacity(declared_passes.len());
        for declared in declared_passes {
            let fs_ep_idx = module
                .entry_points
                .iter()
                .position(|ep| {
                    ep.stage == naga::ShaderStage::Fragment && ep.name == declared.entry_point
                })
                .ok_or_else(|| {
                    ShaderAssemblyError(format!(
                        "@pass '{}' references missing fragment entry point '{}'",
                        declared.name, declared.entry_point
                    ))
                })?;
            let requires_quad_vs =
                geometry != ShaderGeometryKind::Quad && pass_reads_upstream_pass(declared);
            if requires_quad_vs && declared.name == "main" {
                return Err(ShaderAssemblyError(
                    "post-processing @pass cannot be named 'main' on grid/custom geometry because 'vs_main' is reserved for the primary geometry pass; name the pass e.g. 'composite' or 'output'".into(),
                ));
            }
            let vs_ep_idx =
                select_pass_vertex_entry_index(module, Some(&declared.name), requires_quad_vs)?;
            pass_ep_pairs.push((vs_ep_idx, fs_ep_idx));

            let mut used_reads: Vec<(u32, String)> = Vec::new();
            let mut used_tokens: BTreeSet<String> = BTreeSet::new();
            let mut token_to_wgsl_var: BTreeMap<String, String> = BTreeMap::new();
            for (tex_name, &(handle, binding_slot)) in &group0_textures {
                let used = !info.get_entry_point(fs_ep_idx)[handle].is_empty()
                    || !info.get_entry_point(vs_ep_idx)[handle].is_empty();
                if used {
                    let read_token = resolve_group0_read_token(tex_name);
                    used_reads.push((binding_slot, read_token.clone()));
                    used_tokens.insert(read_token.clone());
                    token_to_wgsl_var.insert(read_token, tex_name.clone());
                }
            }

            // Every declared `reads=...` target must actually be sampled by this pass so
            // `shader_hook_runner`'s sorted Group 0 texture binding zip stays 1:1 with `reads`.
            for req in &declared.reads {
                if !used_tokens.contains(req) {
                    let expected_var = parse_pass_prev_read(req)
                        .map(|base| format!("{base}_prev"))
                        .unwrap_or_else(|| req.clone());
                    return Err(ShaderAssemblyError(format!(
                        "@pass '{}' declares 'reads={req}' but entry point '{}' does not sample '{expected_var}'",
                        declared.name, declared.entry_point
                    )));
                }
            }

            // Every sampled named pass texture (same-frame or `.prev`) must be explicitly listed in `reads=...`.
            // Built-in `nux_layer` / `nux_prev` are permitted whether listed explicitly or not.
            for read_token in &used_tokens {
                if read_token == NUX_PASS_INPUT_LAYER || read_token == NUX_PASS_INPUT_PREV {
                    if read_token == NUX_PASS_INPUT_LAYER && hook != ShaderHookKind::LayerEffect {
                        return Err(ShaderAssemblyError(
                            "'nux_layer' is only available in shader-effect hooks".into(),
                        ));
                    }
                    continue;
                }
                if !declared.reads.iter().any(|r| r == read_token) {
                    let var_name = token_to_wgsl_var
                        .get(read_token)
                        .map(String::as_str)
                        .unwrap_or(read_token.as_str());
                    return Err(ShaderAssemblyError(format!(
                        "@pass '{}' samples pass texture '{var_name}' without listing '{read_token}' in 'reads=...'",
                        declared.name
                    )));
                }
            }

            // Canonicalize `reads` in ascending Group 0 texture binding slot order to match
            // `shader_hook_runner.rs` (`tex_bindings.sort_unstable()` zipped with `step.reads`).
            used_reads.sort_by_key(|(slot, _)| *slot);
            let reads_vec: Vec<String> = used_reads.into_iter().map(|(_, name)| name).collect();
            if reads_vec.len() > MAX_NXIF_PASS_READS {
                return Err(ShaderAssemblyError(format!(
                    "@pass '{}' samples {} Group 0 textures, exceeding limit of {MAX_NXIF_PASS_READS}",
                    declared.name,
                    reads_vec.len()
                )));
            }

            resolved_passes.push(ShaderPassSpec {
                name: declared.name.clone(),
                scale: declared.scale,
                entry_point: declared.entry_point.clone(),
                reads: reads_vec,
            });
        }
        let plan = validate_multipass_dag(&resolved_passes)?;
        // Derive static redraw/activity flags ONLY from passes reachable from the final pass
        // so pruned passes never keep waking the frame loop.
        let mut active_eps = BTreeSet::new();
        for &pass_idx in &plan.execution_order {
            let (vs_ep_idx, fs_ep_idx) = pass_ep_pairs[pass_idx];
            active_eps.insert(vs_ep_idx);
            active_eps.insert(fs_ep_idx);
        }
        let has_fb = plan.has_any_feedback();
        (resolved_passes, Some(active_eps), has_fb)
    };

    let mut reads = analyze_static_reads(module, info, hook, reachable_eps.as_ref(), &passes);
    if has_multipass_feedback {
        reads.uses_prev = true;
    }

    let material_flags = if hook == ShaderHookKind::Material3d {
        let has_vertex_hook = module
            .functions
            .iter()
            .any(|(_, f)| f.name.as_deref() == Some("vs_material"));
        let supports_instancing = module
            .entry_points
            .iter()
            .any(|ep| ep.stage == naga::ShaderStage::Vertex && ep.name == "vs_main_instanced");
        let unlit = material_directive.unlit || is_material3d_statically_unlit(module);
        let reads_shadow = !unlit || material3d_user_reads_shadow(module, info);
        Material3dFlags {
            has_vertex_hook,
            supports_instancing,
            reads_shadow,
            unlit,
            double_sided: material_directive.double_sided,
            alpha_mode: material_directive.alpha_mode,
        }
    } else {
        Material3dFlags::default()
    };

    Ok(ShaderInterface {
        hook_kind: hook,
        geometry,
        reads,
        ubo_size,
        fields,
        textures,
        passes,
        material_flags,
    })
}

/// Encode `ShaderInterface` into canonical little-endian `NXIF` bytes for RSTB v4 section `129`.
///
/// Emits v1 bytes when `hook_kind != ShaderHookKind::Material3d` and `interface.passes`
/// is empty (100% backwards-compatible with v1), v2 bytes when named `@pass` stages are
/// present on non-`Material3d` hooks, and v3 bytes (v2 stream + 1-byte `material_flags`)
/// when `hook_kind == ShaderHookKind::Material3d`.
pub(crate) fn encode_shader_interface(
    interface: &ShaderInterface,
) -> Result<Vec<u8>, ShaderAssemblyError> {
    if interface.fields.len() > u8::MAX as usize || interface.textures.len() > u8::MAX as usize {
        return Err(ShaderAssemblyError(
            "NXIF field or texture count exceeds u8".into(),
        ));
    }
    if !interface.passes.is_empty() {
        validate_multipass_dag(&interface.passes)?;
    }
    if interface.hook_kind == ShaderHookKind::Material3d
        && interface.material_flags.alpha_mode > Material3dFlags::ALPHA_ADD
    {
        return Err(ShaderAssemblyError(
            "NXIF invalid material3d alpha_mode".into(),
        ));
    }
    let version = if interface.hook_kind == ShaderHookKind::Material3d {
        NXIF_VERSION_V3
    } else if interface.passes.is_empty() {
        NXIF_VERSION_V1
    } else {
        NXIF_VERSION_V2
    };
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&NXIF_MAGIC);
    bytes.push(version);
    bytes.push(interface.hook_kind as u8);
    bytes.push(interface.geometry as u8);
    bytes.push(interface.reads.to_bits());
    bytes.extend_from_slice(&interface.ubo_size.to_le_bytes());
    bytes.push(interface.fields.len() as u8);
    bytes.push(interface.textures.len() as u8);

    for field in &interface.fields {
        let name_len = u16::try_from(field.name.len()).map_err(|_| {
            ShaderAssemblyError(format!("Inputs field '{}' name exceeds u16", field.name))
        })?;
        bytes.extend_from_slice(&name_len.to_le_bytes());
        bytes.extend_from_slice(field.name.as_bytes());
        bytes.push(field.kind as u8);
        let meta_flags = u8::from(field.default.is_some()) | (u8::from(field.range.is_some()) << 1);
        bytes.push(meta_flags);
        bytes.extend_from_slice(&field.byte_offset.to_le_bytes());
        bytes.extend_from_slice(&field.byte_size.to_le_bytes());
        if let Some(def) = field.default {
            for v in def {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        if let Some((lo, hi)) = field.range {
            bytes.extend_from_slice(&lo.to_le_bytes());
            bytes.extend_from_slice(&hi.to_le_bytes());
        }
    }

    for tex in &interface.textures {
        let name_len = u16::try_from(tex.name.len()).map_err(|_| {
            ShaderAssemblyError(format!("texture '{}' name exceeds u16", tex.name))
        })?;
        bytes.extend_from_slice(&name_len.to_le_bytes());
        bytes.extend_from_slice(tex.name.as_bytes());
        bytes.push(tex.group);
        bytes.push(tex.binding);
        bytes.push(u8::from(tex.sampled));
    }

    if version >= NXIF_VERSION_V2 {
        let pass_count = u8::try_from(interface.passes.len())
            .map_err(|_| ShaderAssemblyError("NXIF pass count exceeds u8".into()))?;
        bytes.push(pass_count);
        for pass in &interface.passes {
            let name_len = u16::try_from(pass.name.len()).map_err(|_| {
                ShaderAssemblyError(format!("@pass '{}' name exceeds u16", pass.name))
            })?;
            bytes.extend_from_slice(&name_len.to_le_bytes());
            bytes.extend_from_slice(pass.name.as_bytes());

            let ep_len = u16::try_from(pass.entry_point.len()).map_err(|_| {
                ShaderAssemblyError(format!(
                    "@pass '{}' entry point '{}' exceeds u16",
                    pass.name, pass.entry_point
                ))
            })?;
            bytes.extend_from_slice(&ep_len.to_le_bytes());
            bytes.extend_from_slice(pass.entry_point.as_bytes());

            bytes.extend_from_slice(&pass.scale.to_le_bytes());

            let read_count = u8::try_from(pass.reads.len())
                .map_err(|_| ShaderAssemblyError("NXIF pass read count exceeds u8".into()))?;
            bytes.push(read_count);
            for read in &pass.reads {
                let rlen = u16::try_from(read.len()).map_err(|_| {
                    ShaderAssemblyError(format!("@pass read target '{read}' exceeds u16"))
                })?;
                bytes.extend_from_slice(&rlen.to_le_bytes());
                bytes.extend_from_slice(read.as_bytes());
            }
        }
    }

    if version == NXIF_VERSION_V3 {
        bytes.push(interface.material_flags.to_bits());
    }

    if bytes.len() > u16::MAX as usize {
        return Err(ShaderAssemblyError(
            "NXIF section exceeds RSTB v4 u16 section limit".into(),
        ));
    }
    Ok(bytes)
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

/// Strictly decode canonical `NXIF` bytes. Returns `None` on malformed input or trailing bytes.
pub fn decode_shader_interface(bytes: &[u8]) -> Option<ShaderInterface> {
    if bytes.get(0..4)? != NXIF_MAGIC {
        return None;
    }
    let mut cursor = 4usize;
    let version = read_u8(bytes, &mut cursor)?;
    if version != NXIF_VERSION_V1 && version != NXIF_VERSION_V2 && version != NXIF_VERSION_V3 {
        return None;
    }
    let hook_kind = ShaderHookKind::from_wire(read_u8(bytes, &mut cursor)?)?;
    if version < NXIF_VERSION_V3 && hook_kind == ShaderHookKind::Material3d {
        return None;
    }
    let geometry = ShaderGeometryKind::from_wire(read_u8(bytes, &mut cursor)?)?;
    let reads = ShaderReadFlags::from_bits(read_u8(bytes, &mut cursor)?)?;
    let ubo_size = read_u32(bytes, &mut cursor)?;
    if ubo_size > MAX_INPUTS_UBO_BYTES || ubo_size % 16 != 0 {
        return None;
    }
    let field_count = usize::from(read_u8(bytes, &mut cursor)?);
    let texture_count = usize::from(read_u8(bytes, &mut cursor)?);

    let mut fields = Vec::with_capacity(field_count);
    for _ in 0..field_count {
        let name = read_string(bytes, &mut cursor)?;
        if name.is_empty() {
            return None;
        }
        let kind = UniformFieldKind::from_wire(read_u8(bytes, &mut cursor)?)?;
        let meta_flags = read_u8(bytes, &mut cursor)?;
        if meta_flags & !0x03 != 0 {
            return None;
        }
        let byte_offset = read_u32(bytes, &mut cursor)?;
        let byte_size = read_u32(bytes, &mut cursor)?;
        if byte_offset.checked_add(byte_size)? > ubo_size {
            return None;
        }
        let default = if (meta_flags & 1) != 0 {
            Some([
                read_f32(bytes, &mut cursor)?,
                read_f32(bytes, &mut cursor)?,
                read_f32(bytes, &mut cursor)?,
                read_f32(bytes, &mut cursor)?,
            ])
        } else {
            None
        };
        let range = if (meta_flags & 2) != 0 {
            let lo = read_f32(bytes, &mut cursor)?;
            let hi = read_f32(bytes, &mut cursor)?;
            if lo > hi {
                return None;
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
        let name = read_string(bytes, &mut cursor)?;
        if name.is_empty() {
            return None;
        }
        let group = read_u8(bytes, &mut cursor)?;
        let binding = read_u8(bytes, &mut cursor)?;
        let sampled_byte = read_u8(bytes, &mut cursor)?;
        if sampled_byte > 1 {
            return None;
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
        let pass_count = usize::from(read_u8(bytes, &mut cursor)?);
        if pass_count > MAX_NXIF_PASSES {
            return None;
        }
        passes.reserve(pass_count);
        for _ in 0..pass_count {
            let name = read_string(bytes, &mut cursor)?;
            let entry_point = read_string(bytes, &mut cursor)?;
            let scale = read_f32(bytes, &mut cursor)?;
            let read_count = usize::from(read_u8(bytes, &mut cursor)?);
            if read_count > MAX_NXIF_PASS_READS {
                return None;
            }
            let mut pass_reads = Vec::with_capacity(read_count);
            for _ in 0..read_count {
                pass_reads.push(read_string(bytes, &mut cursor)?);
            }
            passes.push(ShaderPassSpec {
                name,
                scale,
                entry_point,
                reads: pass_reads,
            });
        }
        if !passes.is_empty() && validate_multipass_dag(&passes).is_err() {
            return None;
        }
    }

    let material_flags = if version == NXIF_VERSION_V3 {
        Material3dFlags::from_bits(read_u8(bytes, &mut cursor)?)?
    } else {
        Material3dFlags::default()
    };

    if cursor != bytes.len() {
        return None;
    }

    Some(ShaderInterface {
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
