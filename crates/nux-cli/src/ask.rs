//! `nux ask <path> [--json]`: structured introspection for agents and humans.
//!
//! - On a `.wgsl` file: parses its `struct Inputs` fields, `///` directives
//!   (`color`, `default`, `range`, `@hook material3d`), Group 1 texture slots,
//!   hook entry points (`vs_main` / `fs_main` / `paint` / `fs_material` /
//!   `vs_material`), `Material3D` unlit metadata, and Group 0 references
//!   (`nux_layer`, `nux_prev`, `time`) via `primer_compile::wgsl::analyze`.
//! - On a `.glb` / `.gltf` file: parses meshes, triangle/vertex counts, bounding
//!   box/sphere, PBR materials, and animation clips via `nux_model3d::read`.
//! - On a `.pr` file: parses components, events, and element IDs via
//!   `primer_compile::read` and `primer_compile::walk_file_in`.
//! - On an Experience folder: inventories `.pr` source files, `.wgsl` shaders
//!   (with reflected inputs), `.luau` scripts, and `.glb`/`.gltf` 3D models
//!   (with parsed bounds, materials, and animation clips).

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use nux_model3d::{AlphaMode, Model};
use primer_compile::syntax::{Declaration, File, Parsed};
use primer_compile::wgsl::{WgslAnalysis, WgslInputKind, WgslProblem, analyze};
use primer_compile::{
    Asset, CheckOptions, LuauScriptInspection, ResolvedMedia, ServerReadGroup, WalkKind,
    check_with_options, format_server_read_advisories_text, inspect_luau, json_string,
    read as parse_primer, server_read_groups_json, walk_file_in,
};
use primer_folder::{AdmissionBudget, CatalogSpec, HostFeatures, ROOT};

use crate::ask_eval::{
    EvalQuery, EvalReadKind, bad_flag_value, parse_bounds_targets, parse_eval_json,
    parse_timestamps, parse_viewport, run_eval,
};
use crate::check::{
    ADVISORIES_FLAG, LIB_FLAG, OwnedResolvedMedia, PLATFORM_FLAG, ROOT_FLAG, STANDALONE_FLAG,
    load_excluding, load_external_libraries, load_resolved_media, parse_lib_arg,
    parse_platform_arg, resolve_cli_platform, resolve_source_file,
};
use crate::glb_budget::{GlbBudgetWarning, model_geometry_counts, single_model_budget_warnings};
use crate::manifest_config::{ProjectKind, TargetPlatform, load_project_config};
use crate::{CLEAN, JSON, REFUSED, asks_help, json_asked, lossy, said};

pub const USAGE: &str = "  nux ask <path> [--json]  Inspect a `.wgsl` shader, `.luau` script, `.glb` (or self-contained `.gltf`) 3D model, audio clip, `.pr` source, or Experience folder.
  nux ask <folder> --advisories [--root <name>] [--lib <pkg>=<dir>]... [--standalone | --platform <standalone|nuxie>] [--json]
      Type-check a Primer folder and report non-blocking structural advisories (including independent server-read dependency groups).
  nux ask <folder> --eval <query_json> [--viewport WxH] [--root <name>] [--json]
      Headlessly evaluate a compiled Experience in `nux-engine` for exact layout `bounds` (`inside`), `text.size`, `path.length`, or `inputs` at `at` timestamps.
      `query_json` accepts target (`id`/`target`/`scene3d`/`element`/`text`/`path`/`shader`/`model3d`, or `targets` array / `\"*\"` for `bounds`), `read`, optional `at`, `viewport`, `prefersReducedMotion`/`reduceMotion`, `prefersColorScheme`/`dark`, `readTexts`, and interactive `steps` (`tap`, `pointerDown`/`Move`/`Up`/`Cancel`, `wait`/`at`, environment toggles).
      Shortcuts: `--bounds <id|id1,id2|*>`, `--text-size <id>`, `--path-length <id>`, `--inputs <id>` with optional `--at 0,0.5,1.0`.
";

const MAX_SCAN_FILES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AskFileKind {
    Primer,
    Wgsl,
    Model,
    Script,
    Audio,
}

fn classify_path(path: &Path) -> Option<AskFileKind> {
    let ext = path.extension().and_then(|e| e.to_str())?;
    if ext.eq_ignore_ascii_case("pr") {
        Some(AskFileKind::Primer)
    } else if ext.eq_ignore_ascii_case("wgsl") {
        Some(AskFileKind::Wgsl)
    } else if ext.eq_ignore_ascii_case("glb") || ext.eq_ignore_ascii_case("gltf") {
        Some(AskFileKind::Model)
    } else if ext.eq_ignore_ascii_case("luau") {
        Some(AskFileKind::Script)
    } else if ext.eq_ignore_ascii_case("wav")
        || ext.eq_ignore_ascii_case("mp3")
        || ext.eq_ignore_ascii_case("ogg")
        || ext.eq_ignore_ascii_case("m4a")
        || ext.eq_ignore_ascii_case("aac")
        || ext.eq_ignore_ascii_case("flac")
    {
        Some(AskFileKind::Audio)
    } else {
        None
    }
}

fn kind_name(kind: WgslInputKind) -> &'static str {
    match kind {
        WgslInputKind::F32 => "f32",
        WgslInputKind::Vec2 => "vec2",
        WgslInputKind::Vec3 => "vec3",
        WgslInputKind::Vec4 => "vec4",
        WgslInputKind::Color => "color",
        WgslInputKind::Bool => "bool",
        WgslInputKind::U32 => "u32",
        WgslInputKind::I32 => "i32",
    }
}

fn problem_detail(p: &WgslProblem) -> (u32, String) {
    match p {
        WgslProblem::UnsupportedFieldType { span, name, found } => {
            (span.start.line, format!("input `{name}` has unsupported type `{found}`"))
        }
        WgslProblem::DuplicateInput { span, name, .. } => {
            (span.start.line, format!("input `{name}` is declared twice"))
        }
        WgslProblem::ReservedFieldName { span, name } => {
            (span.start.line, format!("input `{name}` uses reserved `nux_` prefix"))
        }
        WgslProblem::BadAnnotation { span, detail } => (span.start.line, detail.clone()),
        WgslProblem::ColorOnNonVec4 { span, name, found } => {
            (span.start.line, format!("`color` directive on `{name}` requires `vec4<f32>`, found `{found}`"))
        }
        WgslProblem::DefaultOutOfRange { span, name, detail } => {
            (span.start.line, format!("input `{name}`: {detail}"))
        }
        WgslProblem::ReservedStructRedeclared { span, name } => {
            (span.start.line, format!("reserved struct `{name}` cannot be redeclared"))
        }
        WgslProblem::NonPremultipliedAlpha { span, fn_name, snippet } => (
            span.start.line,
            format!("`{fn_name}` returns non-premultiplied alpha (`{snippet}`); multiply RGB by alpha: `vec4<f32>(rgb * a, a)`"),
        ),
    }
}

fn write_json_f32(out: &mut dyn Write, value: f32) {
    if value.is_finite() {
        let _ = write!(out, "{value}");
    } else {
        let _ = write!(out, "null");
    }
}

fn write_json_f64(out: &mut dyn Write, value: f64) {
    if value.is_finite() {
        let _ = write!(out, "{value}");
    } else {
        let _ = write!(out, "null");
    }
}

fn wgsl_hook_kind(analysis: &WgslAnalysis) -> &'static str {
    if analysis.is_material3d_hook {
        "material3d"
    } else if analysis.has_paint_fn {
        "paint"
    } else if analysis.references_layer {
        "effect"
    } else if analysis.has_fragment_entry || analysis.has_vertex_entry {
        "surface"
    } else {
        "unknown"
    }
}

fn write_wgsl_json(out: &mut dyn Write, label: &str, result: &Result<WgslAnalysis, String>) {
    match result {
        Ok(analysis) => {
            let _ = write!(
                out,
                "{{\"path\":{},\"hook\":{},\"entries\":{{\"vertex\":{},\"fragment\":{},\"paint\":{},\"material3d\":{},\"material3dVertex\":{}}},\"reads\":{{\"layer\":{},\"prev\":{},\"time\":{}}},\"hasVertexHook\":{},\"unlit\":{},\"readsTime\":{},\"inputs\":[",
                json_string(label),
                json_string(wgsl_hook_kind(analysis)),
                analysis.has_vertex_entry,
                analysis.has_fragment_entry,
                analysis.has_paint_fn,
                analysis.has_material3d_fn,
                analysis.has_material3d_vertex_fn,
                analysis.references_layer,
                analysis.references_prev,
                analysis.references_time,
                analysis.has_material3d_vertex_fn,
                analysis.material3d_unlit,
                analysis.references_time,
            );
            for (i, field) in analysis.inputs.iter().enumerate() {
                if i > 0 {
                    let _ = write!(out, ",");
                }
                let _ = write!(
                    out,
                    "{{\"name\":{},\"kind\":{},\"line\":{}",
                    json_string(&field.name),
                    json_string(kind_name(field.kind)),
                    field.span.start.line,
                );
                if let Some(def) = field.default {
                    let count = field.kind.component_count();
                    let _ = write!(out, ",\"default\":[");
                    for (c, &val) in def.iter().take(count).enumerate() {
                        if c > 0 {
                            let _ = write!(out, ",");
                        }
                        write_json_f32(out, val);
                    }
                    let _ = write!(out, "]");
                }
                if let Some((lo, hi)) = field.range {
                    let _ = write!(out, ",\"range\":[");
                    write_json_f32(out, lo);
                    let _ = write!(out, ",");
                    write_json_f32(out, hi);
                    let _ = write!(out, "]");
                }
                let _ = write!(out, "}}");
            }
            let _ = write!(out, "],\"textures\":[");
            for (i, tex) in analysis.textures.iter().enumerate() {
                if i > 0 {
                    let _ = write!(out, ",");
                }
                let _ = write!(
                    out,
                    "{{\"name\":{},\"binding\":{},\"line\":{}}}",
                    json_string(&tex.name),
                    tex.binding,
                    tex.span.start.line,
                );
            }
            let _ = write!(out, "],\"problems\":[");
            for (i, p) in analysis.problems.iter().enumerate() {
                if i > 0 {
                    let _ = write!(out, ",");
                }
                let (line, msg) = problem_detail(p);
                let _ = write!(out, "{{\"line\":{line},\"message\":{}}}", json_string(&msg));
            }
            let _ = write!(out, "]}}");
        }
        Err(error) => {
            let _ = write!(
                out,
                "{{\"path\":{},\"error\":{}}}",
                json_string(label),
                json_string(error),
            );
        }
    }
}

fn write_luau_json(out: &mut dyn Write, label: &str, info: &LuauScriptInspection) {
    let _ = write!(
        out,
        "{{\"path\":{},\"protocol\":{},\"inputs\":[",
        json_string(label),
        json_string(info.protocol),
    );
    for (i, (name, kind, line)) in info.inputs.iter().enumerate() {
        if i > 0 {
            let _ = write!(out, ",");
        }
        let _ = write!(
            out,
            "{{\"name\":{},\"kind\":{},\"line\":{line}}}",
            json_string(name),
            json_string(kind),
        );
    }
    let _ = write!(out, "],\"events\":[");
    for (i, (name, kind, line)) in info.events.iter().enumerate() {
        if i > 0 {
            let _ = write!(out, ",");
        }
        let _ = write!(
            out,
            "{{\"name\":{},\"kind\":{},\"line\":{line}}}",
            json_string(name),
            json_string(kind),
        );
    }
    let _ = write!(out, "],\"models\":");
    write_string_array_json(out, &info.models);
    let _ = write!(out, ",\"materials\":");
    write_string_array_json(out, &info.shaders);
    let _ = write!(out, ",\"images\":");
    write_string_array_json(out, &info.images);
    let _ = write!(out, ",\"audio\":");
    write_string_array_json(out, &info.audio);
    let _ = write!(out, ",\"problems\":[");
    for (i, (line, msg)) in info.problems.iter().enumerate() {
        if i > 0 {
            let _ = write!(out, ",");
        }
        let _ = write!(out, "{{\"line\":{line},\"message\":{}}}", json_string(msg));
    }
    let _ = write!(out, "]}}");
}

fn write_luau_text(out: &mut dyn Write, label: &str, info: &LuauScriptInspection) {
    let _ = writeln!(out, "script {label} (protocol={})", info.protocol);
    if !info.inputs.is_empty() {
        let _ = writeln!(out, "  inputs:");
        for (name, kind, _) in &info.inputs {
            let _ = writeln!(out, "    - {name}: {kind}");
        }
    }
    if !info.events.is_empty() {
        let _ = writeln!(out, "  events:");
        for (name, kind, _) in &info.events {
            let _ = writeln!(out, "    - {name}: {kind}");
        }
    }
    if !info.models.is_empty() {
        let _ = writeln!(out, "  models: {}", info.models.join(", "));
    }
    if !info.shaders.is_empty() {
        let _ = writeln!(out, "  materials/shaders: {}", info.shaders.join(", "));
    }
    if !info.images.is_empty() {
        let _ = writeln!(out, "  images: {}", info.images.join(", "));
    }
    if !info.audio.is_empty() {
        let _ = writeln!(out, "  audio: {}", info.audio.join(", "));
    }
    if !info.problems.is_empty() {
        let _ = writeln!(out, "  problems:");
        for (line, msg) in &info.problems {
            let _ = writeln!(out, "    - line {line}: {msg}");
        }
    }
}

fn write_wgsl_text(out: &mut dyn Write, label: &str, result: &Result<WgslAnalysis, String>) {
    match result {
        Ok(analysis) => {
            let _ = writeln!(out, "shader {label} (hook={})", wgsl_hook_kind(analysis));
            let _ = writeln!(
                out,
                "  entries: vertex={} fragment={} paint={} material3d={} material3d_vertex={}",
                analysis.has_vertex_entry,
                analysis.has_fragment_entry,
                analysis.has_paint_fn,
                analysis.has_material3d_fn,
                analysis.has_material3d_vertex_fn,
            );
            if analysis.is_material3d_hook {
                let _ = writeln!(
                    out,
                    "  material3d: has_vertex_hook={} unlit={}",
                    analysis.has_material3d_vertex_fn, analysis.material3d_unlit,
                );
            }
            if analysis.references_layer || analysis.references_prev || analysis.references_time {
                let _ = writeln!(
                    out,
                    "  reads: layer={} prev={} time={}",
                    analysis.references_layer,
                    analysis.references_prev,
                    analysis.references_time,
                );
            }
            if !analysis.inputs.is_empty() {
                let _ = writeln!(out, "  inputs:");
                for field in &analysis.inputs {
                    let mut line = format!("    - {}: {}", field.name, kind_name(field.kind));
                    if let Some((lo, hi)) = field.range {
                        line.push_str(&format!(" range={lo}..{hi}"));
                    }
                    let _ = writeln!(out, "{line}");
                }
            }
            if !analysis.textures.is_empty() {
                let _ = writeln!(out, "  textures:");
                for tex in &analysis.textures {
                    let _ = writeln!(out, "    - {} (group 1, binding {})", tex.name, tex.binding);
                }
            }
            if !analysis.problems.is_empty() {
                let _ = writeln!(out, "  problems:");
                for p in &analysis.problems {
                    let (line, msg) = problem_detail(p);
                    let _ = writeln!(out, "    - line {line}: {msg}");
                }
            }
        }
        Err(error) => {
            let _ = writeln!(out, "shader {label}");
            let _ = writeln!(out, "  error: {error}");
        }
    }
}

#[derive(Default)]
struct PrimerSummary {
    components: Vec<String>,
    events: Vec<String>,
    element_ids: Vec<String>,
}

fn resolve_no_symlink_primer_file(root: &Path, rel: &Path) -> Option<PathBuf> {
    let components: Vec<&std::ffi::OsStr> = rel
        .components()
        .map(|component| match component {
            std::path::Component::Normal(part) => Some(part),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let (last, parents) = components.split_last()?;
    let mut cur = root.to_path_buf();
    for dir_part in parents {
        cur.push(dir_part);
        let meta = fs::symlink_metadata(&cur).ok()?;
        if !meta.file_type().is_dir() {
            return None;
        }
    }
    let mut file_name = last.to_os_string();
    file_name.push(".pr");
    cur.push(file_name);
    let meta = fs::symlink_metadata(&cur).ok()?;
    meta.file_type().is_file().then_some(cur)
}

fn load_peer_primers(file_path: &Path, file: &File) -> Vec<(String, Parsed)> {
    let Some(parent) = file_path.parent() else {
        return Vec::new();
    };
    let mut search_dirs: Vec<PathBuf> = Vec::new();
    let mut cursor = Some(parent);
    for _ in 0..8 {
        let Some(dir) = cursor else {
            break;
        };
        let main_candidate = dir.join("main.pr");
        if fs::symlink_metadata(&main_candidate)
            .ok()
            .is_some_and(|meta| meta.file_type().is_file())
        {
            search_dirs.push(dir.to_path_buf());
            break;
        }
        cursor = dir.parent();
    }
    let parent_buf = parent.to_path_buf();
    if !search_dirs.contains(&parent_buf) {
        search_dirs.push(parent_buf);
    }

    let mut seen = std::collections::BTreeSet::new();
    let mut peers = Vec::new();
    for used in &file.uses {
        let from = used.from.text.as_str();
        if from.is_empty() || from.starts_with("nuxie/") || !seen.insert(from.to_owned()) {
            continue;
        }
        let rel = from.strip_suffix(".pr").unwrap_or(from);
        if rel.is_empty() {
            continue;
        }
        let rel_path = Path::new(rel);
        for dir in &search_dirs {
            let Some(candidate) = resolve_no_symlink_primer_file(dir, rel_path) else {
                continue;
            };
            if let Ok(text) = fs::read_to_string(&candidate) {
                peers.push((from.to_owned(), parse_primer(&text)));
                break;
            }
        }
    }
    peers
}

fn push_unique(list: &mut Vec<String>, item: String) {
    if !item.is_empty() && !list.contains(&item) {
        list.push(item);
    }
}

fn summarize_primer_file(file: &File, peers: &[(&str, &File)], out: &mut PrimerSummary) {
    for decl in &file.declarations {
        if let Declaration::Event(event) = decl {
            push_unique(&mut out.events, event.name.text.clone());
        }
    }
    for item in walk_file_in(file, peers) {
        match item.kind {
            WalkKind::Component => push_unique(&mut out.components, item.name.to_owned()),
            WalkKind::Element | WalkKind::Use | WalkKind::Row | WalkKind::PreviewUse => {
                if let Some(id) = item.id {
                    push_unique(&mut out.element_ids, id.to_owned());
                }
            }
            WalkKind::Style
            | WalkKind::StyleMember
            | WalkKind::ThemeColor
            | WalkKind::Keyframes
            | WalkKind::Frame
            | WalkKind::Haptic
            | WalkKind::Slot
            | WalkKind::Override => {}
        }
    }
}

fn write_string_array_json(out: &mut dyn Write, items: &[String]) {
    let _ = write!(out, "[");
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            let _ = write!(out, ",");
        }
        let _ = write!(out, "{}", json_string(item));
    }
    let _ = write!(out, "]");
}

fn write_primer_json(
    out: &mut dyn Write,
    label: &str,
    summary: &PrimerSummary,
    parse_errors: &[(u32, String)],
) {
    let _ = write!(out, "{{\"path\":{},\"components\":", json_string(label));
    write_string_array_json(out, &summary.components);
    let _ = write!(out, ",\"events\":");
    write_string_array_json(out, &summary.events);
    let _ = write!(out, ",\"elementIds\":");
    write_string_array_json(out, &summary.element_ids);
    if !parse_errors.is_empty() {
        let _ = write!(out, ",\"problems\":[");
        for (i, (line, msg)) in parse_errors.iter().enumerate() {
            if i > 0 {
                let _ = write!(out, ",");
            }
            let _ = write!(out, "{{\"line\":{line},\"message\":{}}}", json_string(msg));
        }
        let _ = write!(out, "]");
    }
    let _ = write!(out, "}}");
}

fn write_primer_text(
    out: &mut dyn Write,
    label: &str,
    summary: &PrimerSummary,
    parse_errors: &[(u32, String)],
) {
    let _ = writeln!(out, "nux {label}");
    if !summary.components.is_empty() {
        let _ = writeln!(out, "  components: {}", summary.components.join(", "));
    }
    if !summary.events.is_empty() {
        let _ = writeln!(out, "  events: {}", summary.events.join(", "));
    }
    if !summary.element_ids.is_empty() {
        let _ = writeln!(out, "  elementIds: {}", summary.element_ids.join(", "));
    }
    if !parse_errors.is_empty() {
        let _ = writeln!(out, "  problems:");
        for (line, msg) in parse_errors {
            let _ = writeln!(out, "    - line {line}: {msg}");
        }
    }
}

struct MaterialSummary {
    name: Option<String>,
    base_color: [f32; 4],
    metallic: f32,
    roughness: f32,
    alpha_mode: &'static str,
}

struct AnimationSummary {
    name: Option<String>,
    duration: f32,
}

struct ModelSummary {
    meshes: usize,
    draws: usize,
    nodes: usize,
    vertices: usize,
    triangles: usize,
    bytes: u64,
    min: [f32; 3],
    max: [f32; 3],
    size: [f64; 3],
    center: [f64; 3],
    radius: f64,
    materials: Vec<MaterialSummary>,
    animations: Vec<AnimationSummary>,
    bones: Vec<String>,
    morph_targets: Vec<(String, usize)>,
    budget_warnings: Vec<GlbBudgetWarning>,
}

fn alpha_mode_name(mode: AlphaMode) -> &'static str {
    match mode {
        AlphaMode::Opaque => "opaque",
        AlphaMode::Mask { .. } => "mask",
        AlphaMode::Blend => "blend",
    }
}

fn summarize_model(model: &Model, bytes: u64) -> ModelSummary {
    let (vertices, triangles) = model_geometry_counts(model);
    let budget_warnings = single_model_budget_warnings(triangles, bytes);
    let (min, max, size, center, radius) = if model.bounds.is_empty() {
        ([0.0; 3], [0.0; 3], [0.0; 3], [0.0; 3], 0.0)
    } else {
        let min = model.bounds.min;
        let max = model.bounds.max;
        let min64 = [f64::from(min[0]), f64::from(min[1]), f64::from(min[2])];
        let max64 = [f64::from(max[0]), f64::from(max[1]), f64::from(max[2])];
        let size = [max64[0] - min64[0], max64[1] - min64[1], max64[2] - min64[2]];
        let center = [
            0.5 * (min64[0] + max64[0]),
            0.5 * (min64[1] + max64[1]),
            0.5 * (min64[2] + max64[2]),
        ];
        let ext = [0.5 * size[0], 0.5 * size[1], 0.5 * size[2]];
        let radius = (ext[0] * ext[0] + ext[1] * ext[1] + ext[2] * ext[2]).sqrt();
        (min, max, size, center, radius)
    };
    let materials = model
        .materials
        .iter()
        .map(|mat| MaterialSummary {
            name: mat.name.clone(),
            base_color: mat.base_color_factor,
            metallic: mat.metallic_factor,
            roughness: mat.roughness_factor,
            alpha_mode: alpha_mode_name(mat.alpha_mode),
        })
        .collect();
    let animations = model
        .animations
        .iter()
        .map(|anim| AnimationSummary {
            name: anim.name.clone(),
            duration: anim.duration,
        })
        .collect();
    let bones: Vec<String> = model.bone_names();
    let morph_targets: Vec<(String, usize)> = model
        .morph_target_counts()
        .into_iter()
        .enumerate()
        .map(|(i, (name, count))| (name.unwrap_or_else(|| format!("mesh_{i}")), count))
        .collect();
    ModelSummary {
        meshes: model.meshes.len(),
        draws: model.draws.len(),
        nodes: model.nodes.len(),
        vertices,
        triangles,
        bytes,
        min,
        max,
        size,
        center,
        radius,
        materials,
        animations,
        bones,
        morph_targets,
        budget_warnings,
    }
}

fn write_json_vec3_f32(out: &mut dyn Write, v: [f32; 3]) {
    let _ = write!(out, "[");
    write_json_f32(out, v[0]);
    let _ = write!(out, ",");
    write_json_f32(out, v[1]);
    let _ = write!(out, ",");
    write_json_f32(out, v[2]);
    let _ = write!(out, "]");
}

fn write_json_vec3_f64(out: &mut dyn Write, v: [f64; 3]) {
    let _ = write!(out, "[");
    write_json_f64(out, v[0]);
    let _ = write!(out, ",");
    write_json_f64(out, v[1]);
    let _ = write!(out, ",");
    write_json_f64(out, v[2]);
    let _ = write!(out, "]");
}

fn write_model_json(out: &mut dyn Write, label: &str, result: &Result<ModelSummary, String>) {
    match result {
        Ok(model) => {
            let _ = write!(
                out,
                "{{\"path\":{},\"meshes\":{},\"draws\":{},\"nodes\":{},\"vertices\":{},\"triangles\":{},\"bytes\":{},\"bounds\":{{\"min\":",
                json_string(label),
                model.meshes,
                model.draws,
                model.nodes,
                model.vertices,
                model.triangles,
                model.bytes,
            );
            write_json_vec3_f32(out, model.min);
            let _ = write!(out, ",\"max\":");
            write_json_vec3_f32(out, model.max);
            let _ = write!(out, ",\"size\":");
            write_json_vec3_f64(out, model.size);
            let _ = write!(out, ",\"center\":");
            write_json_vec3_f64(out, model.center);
            let _ = write!(out, ",\"radius\":");
            write_json_f64(out, model.radius);
            let _ = write!(out, "}},\"materials\":[");
            for (i, mat) in model.materials.iter().enumerate() {
                if i > 0 {
                    let _ = write!(out, ",");
                }
                let name = mat.name.as_deref().unwrap_or("");
                let [r, g, b, a] = mat.base_color;
                let _ = write!(out, "{{\"name\":{},\"baseColor\":[", json_string(name));
                write_json_f32(out, r);
                let _ = write!(out, ",");
                write_json_f32(out, g);
                let _ = write!(out, ",");
                write_json_f32(out, b);
                let _ = write!(out, ",");
                write_json_f32(out, a);
                let _ = write!(out, "],\"metallic\":");
                write_json_f32(out, mat.metallic);
                let _ = write!(out, ",\"roughness\":");
                write_json_f32(out, mat.roughness);
                let _ = write!(out, ",\"alphaMode\":{}}}", json_string(mat.alpha_mode));
            }
            let _ = write!(out, "],\"animations\":[");
            for (i, anim) in model.animations.iter().enumerate() {
                if i > 0 {
                    let _ = write!(out, ",");
                }
                let name = anim.name.as_deref().unwrap_or("");
                let _ = write!(out, "{{\"name\":{},\"duration\":", json_string(name));
                write_json_f32(out, anim.duration);
                let _ = write!(out, "}}");
            }
            let _ = write!(out, "],\"bones\":[");
            for (i, bone) in model.bones.iter().enumerate() {
                if i > 0 {
                    let _ = write!(out, ",");
                }
                let _ = write!(out, "{}", json_string(bone));
            }
            let _ = write!(out, "],\"morphTargets\":[");
            for (i, (mesh_name, count)) in model.morph_targets.iter().enumerate() {
                if i > 0 {
                    let _ = write!(out, ",");
                }
                let _ = write!(
                    out,
                    "{{\"mesh\":{},\"count\":{count}}}",
                    json_string(mesh_name),
                );
            }
            let _ = write!(out, "],\"budget_warnings\":[");
            for (i, warning) in model.budget_warnings.iter().enumerate() {
                if i > 0 {
                    let _ = write!(out, ",");
                }
                let _ = write!(
                    out,
                    "{{\"id\":{},\"metric\":{},\"actual\":{},\"limit\":{},\"message\":{},\"fix\":{}}}",
                    json_string(warning.id),
                    json_string(warning.metric),
                    warning.actual,
                    warning.limit,
                    json_string(&warning.message),
                    json_string(&warning.fix),
                );
            }
            let _ = write!(out, "]}}");
        }
        Err(error) => {
            let _ = write!(
                out,
                "{{\"path\":{},\"error\":{}}}",
                json_string(label),
                json_string(error),
            );
        }
    }
}

fn write_model_text(out: &mut dyn Write, label: &str, result: &Result<ModelSummary, String>) {
    match result {
        Ok(model) => {
            let _ = writeln!(out, "model3d {label}");
            let _ = writeln!(
                out,
                "  meshes: {}  draws: {}  nodes: {}  vertices: {}  triangles: {}  bytes: {}",
                model.meshes,
                model.draws,
                model.nodes,
                model.vertices,
                model.triangles,
                model.bytes,
            );
            let _ = writeln!(
                out,
                "  bounds: size=({:.3}, {:.3}, {:.3}) center=({:.3}, {:.3}, {:.3}) radius={:.3}",
                model.size[0],
                model.size[1],
                model.size[2],
                model.center[0],
                model.center[1],
                model.center[2],
                model.radius,
            );
            if !model.materials.is_empty() {
                let _ = writeln!(out, "  materials:");
                for (i, mat) in model.materials.iter().enumerate() {
                    let fallback = format!("material_{i}");
                    let name = mat.name.as_deref().unwrap_or(&fallback);
                    let _ = writeln!(
                        out,
                        "    - {name}: metallic={:.2} roughness={:.2} alpha={}",
                        mat.metallic, mat.roughness, mat.alpha_mode,
                    );
                }
            }
            if !model.animations.is_empty() {
                let _ = writeln!(out, "  animations:");
                for (i, anim) in model.animations.iter().enumerate() {
                    match anim.name.as_deref().filter(|s| !s.is_empty()) {
                        Some(name) => {
                            let _ = writeln!(out, "    - {name}: {:.2}s", anim.duration);
                        }
                        None => {
                            let _ = writeln!(
                                out,
                                "    - (unnamed clip #{i}; cannot be selected by clip=): {:.2}s",
                                anim.duration,
                            );
                        }
                    }
                }
            }
            if !model.bones.is_empty() {
                let _ = writeln!(out, "  bones ({}): {}", model.bones.len(), model.bones.join(", "));
            }
            if !model.morph_targets.is_empty() {
                let _ = writeln!(out, "  morphTargets:");
                for (mesh_name, count) in &model.morph_targets {
                    let _ = writeln!(out, "    - {mesh_name}: {count} targets");
                }
            }
            if !model.budget_warnings.is_empty() {
                let _ = writeln!(out, "  budget_warnings:");
                for warning in &model.budget_warnings {
                    let _ = writeln!(out, "    - warning {}: {}", warning.id, warning.message);
                    let _ = writeln!(out, "      fix: {}", warning.fix);
                }
            }
        }
        Err(error) => {
            let _ = writeln!(out, "model3d {label}");
            let _ = writeln!(out, "  error: {error}");
        }
    }
}

fn collect_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, PathBuf, AskFileKind)>,
    scan_errors: &mut Vec<(String, String)>,
    truncated: &mut bool,
) {
    if *truncated {
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            let rel = dir
                .strip_prefix(root)
                .ok()
                .filter(|p| !p.as_os_str().is_empty())
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|| dir.display().to_string());
            scan_errors.push((rel, error.to_string()));
            return;
        }
    };
    let mut children: Vec<(PathBuf, fs::FileType)> = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(error) => {
                let rel = dir
                    .strip_prefix(root)
                    .ok()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|| dir.display().to_string());
                scan_errors.push((rel, error.to_string()));
                continue;
            }
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        children.push((entry.path(), file_type));
    }
    children.sort_by(|a, b| a.0.cmp(&b.0));
    for (path, file_type) in children {
        if *truncated {
            break;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        if file_type.is_dir() {
            collect_files(root, &path, out, scan_errors, truncated);
        } else if file_type.is_file()
            && let Some(kind) = classify_path(&path)
            && let Ok(rel) = path.strip_prefix(root)
        {
            if out.len() >= MAX_SCAN_FILES {
                *truncated = true;
                break;
            }
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            out.push((rel_str, path, kind));
        }
    }
}

pub fn run(args: &[OsString], out: &mut dyn Write) -> i32 {
    if asks_help(args) {
        let _ = writeln!(out, "Usage:\n{USAGE}");
        return CLEAN;
    }
    let json = json_asked(args);
    let mut target: Option<&OsString> = None;
    let mut eval_json_raw: Option<String> = None;
    let mut shortcut: Option<(EvalReadKind, String)> = None;
    let mut at_override: Option<Vec<f64>> = None;
    let mut viewport_override: Option<(f32, f32)> = None;
    let mut root_override: Option<String> = None;
    let mut advisories_mode = false;
    let mut libs: Vec<(String, PathBuf)> = Vec::new();
    let mut standalone_flag = false;
    let mut platform_flag: Option<TargetPlatform> = None;

    let mut idx = 0usize;
    while let Some(arg) = args.get(idx) {
        idx = idx.saturating_add(1);
        if arg == JSON {
            continue;
        }
        let text = lossy(arg);
        match text.as_str() {
            ADVISORIES_FLAG => {
                if advisories_mode {
                    return said::say(
                        out,
                        json,
                        &[said::Said::about_line(
                            &said::FLAG_TWICE,
                            format!("`{ADVISORIES_FLAG}` is given twice"),
                        )],
                    );
                }
                advisories_mode = true;
            }
            STANDALONE_FLAG => {
                if standalone_flag {
                    return said::say(
                        out,
                        json,
                        &[said::Said::about_line(
                            &said::FLAG_TWICE,
                            format!("`{STANDALONE_FLAG}` is given twice"),
                        )],
                    );
                }
                standalone_flag = true;
            }
            "--eval" | "--bounds" | "--text-size" | "--path-length" | "--inputs" | "--at"
            | "--viewport" | ROOT_FLAG | LIB_FLAG | PLATFORM_FLAG => {
                let Some(next) = args.get(idx) else {
                    return bad_flag_value(out, json, format!("`{text}` requires a value"));
                };
                idx = idx.saturating_add(1);
                let val = lossy(next);
                match text.as_str() {
                    "--eval" => {
                        if eval_json_raw.is_some() || shortcut.is_some() {
                            return said::say(
                                out,
                                json,
                                &[said::Said::about_line(
                                    &said::FLAG_TWICE,
                                    "`nux ask` accepts only one query flag (`--eval`, `--bounds`, `--text-size`, `--path-length`, or `--inputs`)".to_owned(),
                                )],
                            );
                        }
                        eval_json_raw = Some(val);
                    }
                    "--bounds" | "--text-size" | "--path-length" | "--inputs" => {
                        if eval_json_raw.is_some() || shortcut.is_some() {
                            return said::say(
                                out,
                                json,
                                &[said::Said::about_line(
                                    &said::FLAG_TWICE,
                                    "`nux ask` accepts only one query flag (`--eval`, `--bounds`, `--text-size`, `--path-length`, or `--inputs`)".to_owned(),
                                )],
                            );
                        }
                        let kind = match text.as_str() {
                            "--bounds" => EvalReadKind::Bounds,
                            "--text-size" => EvalReadKind::TextSize,
                            "--path-length" => EvalReadKind::PathLength,
                            _ => EvalReadKind::Inputs,
                        };
                        if val.is_empty() {
                            return bad_flag_value(
                                out,
                                json,
                                format!("`{text}` requires a non-empty element ID"),
                            );
                        }
                        shortcut = Some((kind, val));
                    }
                    "--at" => match parse_timestamps(&val) {
                        Ok(times) => at_override = Some(times),
                        Err(msg) => return bad_flag_value(out, json, msg),
                    },
                    "--viewport" => match parse_viewport(&val) {
                        Ok(vp) => viewport_override = Some(vp),
                        Err(msg) => return bad_flag_value(out, json, msg),
                    },
                    ROOT_FLAG => {
                        if root_override.is_some() {
                            return said::say(
                                out,
                                json,
                                &[said::Said::about_line(
                                    &said::FLAG_TWICE,
                                    format!("`{ROOT_FLAG}` is given twice"),
                                )],
                            );
                        }
                        root_override = Some(val);
                    }
                    LIB_FLAG => match parse_lib_arg(&val) {
                        Ok((prefix, dir)) => {
                            if libs.iter().any(|(existing, _)| existing == &prefix) {
                                return said::say(
                                    out,
                                    json,
                                    &[said::Said::about_line(
                                        &said::FLAG_TWICE,
                                        format!("`{LIB_FLAG}` is given twice for library `{prefix}`"),
                                    )],
                                );
                            }
                            libs.push((prefix, dir));
                        }
                        Err(s) => return said::say(out, json, &[s]),
                    },
                    PLATFORM_FLAG => {
                        if platform_flag.is_some() {
                            return said::say(
                                out,
                                json,
                                &[said::Said::about_line(
                                    &said::FLAG_TWICE,
                                    format!("`{PLATFORM_FLAG}` is given twice"),
                                )],
                            );
                        }
                        match parse_platform_arg(&val) {
                            Ok(platform) => platform_flag = Some(platform),
                            Err(s) => return said::say(out, json, &[s]),
                        }
                    }
                    _ => {}
                }
            }
            _ if text.starts_with('-') => {
                let message = format!("`nux ask` takes no flag `{text}`");
                return said::say(out, json, &[said::Said::about_line(&said::UNKNOWN_FLAG, message)]);
            }
            _ => {
                if target.is_some() {
                    let message =
                        format!("`nux ask` takes one file or folder, and `{text}` is another");
                    return said::say(
                        out,
                        json,
                        &[said::Said::about_line(&said::EXTRA_ARGUMENT, message)],
                    );
                }
                target = Some(arg);
            }
        }
    }

    let Some(target) = target else {
        let message = "`nux ask` needs a `.wgsl` file, `.glb`/`.gltf` 3D model, `.pr` source, or Experience folder: `nux ask <path>`".to_owned();
        return said::say(out, json, &[said::Said::about_line(&said::NO_FOLDER, message)]);
    };

    let platform = match resolve_cli_platform(standalone_flag, platform_flag) {
        Ok(p) => p,
        Err(s) => return said::say(out, json, &[s]),
    };

    let is_eval_mode = eval_json_raw.is_some() || shortcut.is_some();
    if is_eval_mode && advisories_mode {
        return bad_flag_value(
            out,
            json,
            format!("`{ADVISORIES_FLAG}` cannot be combined with evaluation queries"),
        );
    }
    if !is_eval_mode && (at_override.is_some() || viewport_override.is_some()) {
        let message = "`--at` and `--viewport` require an evaluation query (`--eval`, `--bounds`, `--text-size`, `--path-length`, or `--inputs`)".to_owned();
        return said::say(out, json, &[said::Said::about_line(&said::UNKNOWN_FLAG, message)]);
    }
    if !advisories_mode && (!libs.is_empty() || platform.is_some()) {
        let message = "`--lib`, `--standalone`, and `--platform` require `--advisories`".to_owned();
        return said::say(out, json, &[said::Said::about_line(&said::UNKNOWN_FLAG, message)]);
    }
    if !is_eval_mode && !advisories_mode && root_override.is_some() {
        let message = "`--root` requires `--advisories` or an evaluation query (`--eval`, `--bounds`, `--text-size`, `--path-length`, or `--inputs`)".to_owned();
        return said::say(out, json, &[said::Said::about_line(&said::UNKNOWN_FLAG, message)]);
    }

    if advisories_mode {
        return run_advisories(
            Path::new(target),
            root_override.as_deref(),
            &libs,
            platform,
            json,
            out,
        );
    }

    if is_eval_mode {
        let emit_json = json || eval_json_raw.is_some();
        let mut query = if let Some(raw) = eval_json_raw {
            match parse_eval_json(&raw) {
                Ok(q) => q,
                Err(msg) => return bad_flag_value(out, emit_json, msg),
            }
        } else if let Some((read, id)) = shortcut {
            let (target_id, targets, all_targets) = if read == EvalReadKind::Bounds {
                match parse_bounds_targets(&id) {
                    Ok(parsed) => parsed,
                    Err(msg) => return bad_flag_value(out, emit_json, msg),
                }
            } else {
                (id, None, false)
            };
            EvalQuery {
                target: target_id,
                targets,
                all_targets,
                read,
                at: vec![0.0],
                at_explicit: false,
                viewport: None,
                event: None,
                component: None,
                reduce_motion: false,
                dark: false,
                steps: Vec::new(),
                read_texts: Vec::new(),
            }
        } else {
            return bad_flag_value(out, emit_json, "missing evaluation query".to_owned());
        };
        if let Some(times) = at_override {
            query.at = times;
            query.at_explicit = true;
        }
        let root_name = root_override.as_deref().unwrap_or(primer_folder::ROOT);
        return run_eval(Path::new(target), root_name, &query, viewport_override, emit_json, out);
    }

    let path = Path::new(target);
    if path.is_file() {
        let label = path.display().to_string();
        return match classify_path(path) {
            Some(AskFileKind::Model) => {
                let bytes = match fs::read(path) {
                    Ok(data) => data,
                    Err(error) => {
                        let message = format!("could not read `{label}`: {error}");
                        return said::say(out, json, &[said::Said::about(&said::NO_FOLDER, label, message)]);
                    }
                };
                let file_bytes = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                let result = nux_model3d::read(&bytes)
                    .map(|model| summarize_model(&model, file_bytes))
                    .map_err(|e| e.to_string());
                let ok = result.is_ok();
                if json {
                    write_model_json(out, &label, &result);
                    let _ = writeln!(out);
                } else {
                    write_model_text(out, &label, &result);
                }
                if ok { CLEAN } else { REFUSED }
            }
            Some(AskFileKind::Primer) => {
                let source = match fs::read_to_string(path) {
                    Ok(text) => text,
                    Err(error) => {
                        let message = format!("could not read `{label}`: {error}");
                        return said::say(out, json, &[said::Said::about(&said::NO_FOLDER, label, message)]);
                    }
                };
                let parsed = parse_primer(&source);
                let peers = load_peer_primers(path, &parsed.file);
                let peer_refs: Vec<(&str, &File)> = peers
                    .iter()
                    .map(|(from, peer)| (from.as_str(), &peer.file))
                    .collect();
                let mut summary = PrimerSummary::default();
                summarize_primer_file(&parsed.file, &peer_refs, &mut summary);
                let parse_errors: Vec<(u32, String)> = parsed
                    .refusals
                    .iter()
                    .map(|r| (r.at.start.line, r.message.clone()))
                    .collect();
                if json {
                    write_primer_json(out, &label, &summary, &parse_errors);
                    let _ = writeln!(out);
                } else {
                    write_primer_text(out, &label, &summary, &parse_errors);
                }
                if parse_errors.is_empty() { CLEAN } else { REFUSED }
            }
            Some(AskFileKind::Wgsl) => {
                let source = match fs::read_to_string(path) {
                    Ok(text) => text,
                    Err(error) => {
                        let message = format!("could not read `{label}`: {error}");
                        return said::say(out, json, &[said::Said::about(&said::NO_FOLDER, label, message)]);
                    }
                };
                let analysis = analyze(&source);
                let ok = analysis.problems.is_empty();
                let result = Ok(analysis);
                if json {
                    write_wgsl_json(out, &label, &result);
                    let _ = writeln!(out);
                } else {
                    write_wgsl_text(out, &label, &result);
                }
                if ok { CLEAN } else { REFUSED }
            }
            Some(AskFileKind::Script) => {
                let source = match fs::read_to_string(path) {
                    Ok(text) => text,
                    Err(error) => {
                        let message = format!("could not read `{label}`: {error}");
                        return said::say(out, json, &[said::Said::about(&said::NO_FOLDER, label, message)]);
                    }
                };
                let info = inspect_luau(&source);
                let ok = info.problems.is_empty();
                if json {
                    write_luau_json(out, &label, &info);
                    let _ = writeln!(out);
                } else {
                    write_luau_text(out, &label, &info);
                }
                if ok { CLEAN } else { REFUSED }
            }
            Some(AskFileKind::Audio) => {
                let bytes = match fs::metadata(path) {
                    Ok(meta) => meta.len(),
                    Err(error) => {
                        let message = format!("could not read `{label}`: {error}");
                        return said::say(out, json, &[said::Said::about(&said::NO_FOLDER, label, message)]);
                    }
                };
                if json {
                    let _ = writeln!(out, "{{\"path\":{},\"kind\":\"audio\",\"bytes\":{bytes}}}", json_string(&label));
                } else {
                    let _ = writeln!(out, "audio {label} ({bytes} bytes)");
                }
                CLEAN
            }
            None => {
                let message = format!(
                    "`nux ask` inspects `.wgsl`, `.luau`, `.glb`/`.gltf`, audio clips, `.pr`, or an Experience folder; `{label}` is not a supported file"
                );
                said::say(out, json, &[said::Said::about(&said::NO_FOLDER, label, message)])
            }
        };
    }

    if path.is_dir() {
        let mut files = Vec::new();
        let mut source_errors: Vec<(String, String)> = Vec::new();
        let mut truncated = false;
        collect_files(path, path, &mut files, &mut source_errors, &mut truncated);

        let mut sources: Vec<String> = Vec::new();
        let mut parsed_primers: Vec<(String, Parsed)> = Vec::new();
        let mut scripts: Vec<String> = Vec::new();
        let mut audio: Vec<String> = Vec::new();
        let mut models: Vec<(String, Result<ModelSummary, String>)> = Vec::new();
        let mut shaders: Vec<(String, Result<WgslAnalysis, String>)> = Vec::new();
        let mut has_problems = !source_errors.is_empty();

        for (rel, full, kind) in files {
            match kind {
                AskFileKind::Primer => {
                    match fs::read_to_string(&full) {
                        Ok(text) => {
                            let parsed = parse_primer(&text);
                            for refusal in &parsed.refusals {
                                has_problems = true;
                                source_errors.push((
                                    rel.clone(),
                                    format!("line {}: {}", refusal.at.start.line, refusal.message),
                                ));
                            }
                            parsed_primers.push((rel.clone(), parsed));
                        }
                        Err(e) => {
                            has_problems = true;
                            source_errors.push((rel.clone(), e.to_string()));
                        }
                    }
                    sources.push(rel);
                }
                AskFileKind::Script => {
                    scripts.push(rel);
                }
                AskFileKind::Audio => {
                    audio.push(rel);
                }
                AskFileKind::Model => {
                    let parsed = match fs::read(&full) {
                        Ok(bytes) => {
                            let file_bytes = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                            nux_model3d::read(&bytes)
                                .map(|model| summarize_model(&model, file_bytes))
                                .map_err(|e| e.to_string())
                        }
                        Err(e) => Err(e.to_string()),
                    };
                    if parsed.is_err() {
                        has_problems = true;
                    }
                    models.push((rel, parsed));
                }
                AskFileKind::Wgsl => {
                    let inspected = match fs::read_to_string(&full) {
                        Ok(text) => {
                            let analysis = analyze(&text);
                            if !analysis.problems.is_empty() {
                                has_problems = true;
                            }
                            Ok(analysis)
                        }
                        Err(e) => {
                            has_problems = true;
                            Err(e.to_string())
                        }
                    };
                    shaders.push((rel, inspected));
                }
            }
        }

        let mut primer_summary = PrimerSummary::default();
        let peer_refs: Vec<(&str, &File)> = parsed_primers
            .iter()
            .map(|(rel, parsed)| (rel.as_str(), &parsed.file))
            .collect();
        for (_, parsed) in &parsed_primers {
            summarize_primer_file(&parsed.file, &peer_refs, &mut primer_summary);
        }
        let server_read_advisories = if source_errors.is_empty() {
            best_effort_folder_advisories(path)
        } else {
            Vec::new()
        };

        if json {
            let _ = write!(
                out,
                "{{\"folder\":{},\"truncated\":{},\"sources\":[",
                json_string(&path.display().to_string()),
                truncated,
            );
            for (i, s) in sources.iter().enumerate() {
                if i > 0 {
                    let _ = write!(out, ",");
                }
                let _ = write!(out, "{}", json_string(s));
            }
            let _ = write!(out, "],\"shaders\":[");
            for (i, (rel, analysis)) in shaders.iter().enumerate() {
                if i > 0 {
                    let _ = write!(out, ",");
                }
                write_wgsl_json(out, rel, analysis);
            }
            let _ = write!(out, "],\"scripts\":[");
            for (i, s) in scripts.iter().enumerate() {
                if i > 0 {
                    let _ = write!(out, ",");
                }
                let _ = write!(out, "{}", json_string(s));
            }
            let _ = write!(out, "],\"audio\":");
            write_string_array_json(out, &audio);
            let _ = write!(out, ",\"models\":[");
            for (i, (rel, parsed)) in models.iter().enumerate() {
                if i > 0 {
                    let _ = write!(out, ",");
                }
                write_model_json(out, rel, parsed);
            }
            let _ = write!(out, "],\"components\":");
            write_string_array_json(out, &primer_summary.components);
            let _ = write!(out, ",\"events\":");
            write_string_array_json(out, &primer_summary.events);
            let _ = write!(out, ",\"elementIds\":");
            write_string_array_json(out, &primer_summary.element_ids);
            if !server_read_advisories.is_empty() {
                let _ = write!(
                    out,
                    ",\"advisories\":{{\"independent_server_reads\":{}}}",
                    server_read_groups_json(&server_read_advisories)
                );
            }
            if !source_errors.is_empty() {
                let _ = write!(out, ",\"errors\":[");
                for (i, (rel, error)) in source_errors.iter().enumerate() {
                    if i > 0 {
                        let _ = write!(out, ",");
                    }
                    let _ = write!(
                        out,
                        "{{\"path\":{},\"error\":{}}}",
                        json_string(rel),
                        json_string(error),
                    );
                }
                let _ = write!(out, "]");
            }
            let _ = writeln!(out, "}}");
        } else {
            let _ = writeln!(out, "folder {}", path.display());
            let _ = writeln!(
                out,
                "  sources: {}  shaders: {}  scripts: {}  models: {}  audio: {}",
                sources.len(),
                shaders.len(),
                scripts.len(),
                models.len(),
                audio.len(),
            );
            if truncated {
                let _ = writeln!(
                    out,
                    "  warning: inventory truncated at {MAX_SCAN_FILES} supported files"
                );
            }
            for (rel, error) in &source_errors {
                let _ = writeln!(out, "  error: {rel}: {error}");
            }
            for (rel, analysis) in &shaders {
                write_wgsl_text(out, rel, analysis);
            }
            for (rel, parsed) in &models {
                write_model_text(out, rel, parsed);
            }
            if !server_read_advisories.is_empty() {
                let _ = out.write_all(
                    format_server_read_advisories_text(&server_read_advisories).as_bytes(),
                );
            }
        }
        return if has_problems { REFUSED } else { CLEAN };
    }

    let label = path.display().to_string();
    let message = format!("`{label}` is neither a file nor a folder");
    said::say(out, json, &[said::Said::about(&said::NO_FOLDER, label, message)])
}

enum AdvisoryQueryOutcome {
    Groups(Vec<ServerReadGroup>),
    Refused(String),
    CommandError(Vec<said::Said>),
}

fn query_folder_advisories(
    folder: &Path,
    root_override: Option<&str>,
    cli_libs: &[(String, PathBuf)],
    platform: Option<TargetPlatform>,
    json: bool,
) -> AdvisoryQueryOutcome {
    if let Err(s) = crate::check::ensure_folder(folder) {
        return AdvisoryQueryOutcome::CommandError(vec![s]);
    }
    let config = match load_project_config(folder) {
        Ok(cfg) => cfg,
        Err(s) => return AdvisoryQueryOutcome::CommandError(vec![s]),
    };
    if config.as_ref().is_some_and(|c| c.kind == ProjectKind::Lib) {
        return AdvisoryQueryOutcome::CommandError(vec![said::Said::about_line(
            &said::BAD_VALUE,
            "`nux ask --advisories` runs on an `[app]` folder, not a `[lib]` package".to_owned(),
        )]);
    }
    let catalog = match &config {
        Some(cfg) => match cfg.resolve_catalog(platform) {
            Ok(catalog) => catalog,
            Err(msg) => {
                return AdvisoryQueryOutcome::CommandError(vec![said::Said::about_line(
                    &said::BAD_VALUE,
                    msg,
                )]);
            }
        },
        None => match platform {
            Some(TargetPlatform::Standalone) => CatalogSpec::STANDALONE,
            Some(TargetPlatform::Nuxie) | None => CatalogSpec::HOSTED,
        },
    };
    let budget = config.as_ref().map_or(AdmissionBudget::Mobile, |c| c.budget);
    let allow_hatches = config.as_ref().is_some_and(|c| c.host_hatches);
    let libraries = match load_external_libraries(folder, config.as_ref(), cli_libs) {
        Ok(libraries) => libraries,
        Err(s) => return AdvisoryQueryOutcome::CommandError(s),
    };
    let loaded = match load_excluding(folder, &libraries.excluded_dirs) {
        Ok(loaded) => loaded,
        Err(s) => return AdvisoryQueryOutcome::CommandError(s),
    };
    let host_modules: Vec<String> = config
        .as_ref()
        .map(|c| c.modules.keys().cloned().collect())
        .unwrap_or_default();
    let targets: Vec<String> = config
        .as_ref()
        .and_then(|c| c.targets.clone())
        .unwrap_or_default();
    let declared_capabilities: Option<Vec<String>> = config
        .as_ref()
        .and_then(|c| c.required_capabilities.clone());
    let root_name = root_override
        .map(str::to_owned)
        .or_else(|| config.and_then(|c| c.root))
        .unwrap_or_else(|| ROOT.to_owned());

    let handed: Vec<(&str, &str)> = loaded
        .files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let rows: Vec<Asset<'_>> = loaded
        .assets
        .iter()
        .map(|(path, kind, bytes)| Asset {
            path: path.as_str(),
            kind: *kind,
            bytes: *bytes,
        })
        .collect();
    let owned_media = load_resolved_media(folder, &loaded.assets);
    let resolved_media: Vec<ResolvedMedia<'_>> =
        owned_media.iter().map(OwnedResolvedMedia::as_resolved).collect();
    let drawings = crate::symbols::symbol_drawings();
    let pkg_buffers = libraries.graph.buffers();
    let borrowed_pkgs = pkg_buffers.build(&libraries.graph);
    let external = borrowed_pkgs.as_external_packages();
    let module_tags: Vec<&str> = host_modules.iter().map(String::as_str).collect();
    let target_refs: Vec<&str> = targets.iter().map(String::as_str).collect();
    let cap_refs_storage: Option<Vec<&str>> = declared_capabilities
        .as_ref()
        .map(|caps| caps.iter().map(String::as_str).collect());
    let host_features = HostFeatures {
        allow_hatches,
        allow_host_modules: !module_tags.is_empty(),
        host_modules: &module_tags,
    };

    match check_with_options(
        &handed,
        CheckOptions {
            assets: &rows,
            drawings: &drawings,
            media: &resolved_media,
            external,
            catalog,
            budget,
            host_features,
            targets: &target_refs,
            declared_capabilities: cap_refs_storage.as_deref(),
            verify_edits: false,
            preview_empty_root: false,
            collect_refs: false,
            collect_redundant_some: false,
            library_package: None,
            library_exports: None,
        },
        &root_name,
    ) {
        Ok(checked) => {
            let groups = checked
                .server_read_advisories
                .into_iter()
                .map(|mut group| {
                    group.file = resolve_source_file(&loaded.files, &group.file);
                    group
                })
                .collect();
            AdvisoryQueryOutcome::Groups(groups)
        }
        Err(refused) => {
            let lib_files = libraries.module_texts();
            let all_files: Vec<(&str, &str)> = loaded
                .files
                .iter()
                .chain(lib_files.iter())
                .map(|(path, text)| (path.as_str(), text.as_str()))
                .collect();
            let rendered = if json {
                format!("{}\n", refused.json())
            } else {
                refused.text(&all_files)
            };
            AdvisoryQueryOutcome::Refused(rendered)
        }
    }
}

fn best_effort_folder_advisories(folder: &Path) -> Vec<ServerReadGroup> {
    match query_folder_advisories(folder, None, &[], None, false) {
        AdvisoryQueryOutcome::Groups(groups) => groups,
        AdvisoryQueryOutcome::Refused(_) | AdvisoryQueryOutcome::CommandError(_) => Vec::new(),
    }
}

fn run_advisories(
    folder: &Path,
    root_override: Option<&str>,
    cli_libs: &[(String, PathBuf)],
    platform: Option<TargetPlatform>,
    json: bool,
    out: &mut dyn Write,
) -> i32 {
    match query_folder_advisories(folder, root_override, cli_libs, platform, json) {
        AdvisoryQueryOutcome::Groups(groups) => {
            if json {
                let _ = writeln!(
                    out,
                    "{{\"folder\":{},\"advisories\":{{\"independent_server_reads\":{}}}}}",
                    json_string(&folder.display().to_string()),
                    server_read_groups_json(&groups)
                );
            } else {
                let _ = writeln!(out, "folder {}", folder.display());
                let _ = out.write_all(format_server_read_advisories_text(&groups).as_bytes());
            }
            CLEAN
        }
        AdvisoryQueryOutcome::Refused(rendered) => {
            let _ = out.write_all(rendered.as_bytes());
            REFUSED
        }
        AdvisoryQueryOutcome::CommandError(saids) => said::say(out, json, &saids),
    }
}
