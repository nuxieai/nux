//! Non-blocking 120 Hz mobile triangle-count and file-size budget advisories
//! for `.glb` / `.gltf` 3D models inspected by `nux ask` and validated by
//! `nux check`.
//!
//! These thresholds reflect Bat Phone 120 Hz frame-budget measurements:
//! - Single hero `.glb`: `<= 40,000` triangles (`HERO_TRIANGLE_BUDGET`)
//! - Active `<scene3d>` / workspace summed `.glb`s: `<= 80,000` triangles
//!   (`SCENE_TRIANGLE_BUDGET`)
//! - Single `.glb` file size: `<= 10 MiB` (`MAX_GLB_ADVISORY_BYTES`)

use std::collections::BTreeSet;

use nux_model3d::Model;
use primer_compile::refusals::Place;
use primer_compile::syntax::{Pos, Span};
use primer_compile::warnings::{Warning, Warnings};
use primer_compile::{MediaKind, MediaStep};

/// Single hero `.glb` triangle budget for 120 Hz mobile rendering.
pub(crate) const HERO_TRIANGLE_BUDGET: usize = 40_000;
/// Active `<scene3d>` / workspace summed triangle budget for 120 Hz mobile rendering.
pub(crate) const SCENE_TRIANGLE_BUDGET: usize = 80_000;
/// Single `.glb` file-size advisory budget (10 MiB = 10,485,760 bytes).
pub(crate) const MAX_GLB_ADVISORY_BYTES: u64 = 10 * 1024 * 1024;

/// Warning ID when a single `.glb` exceeds the 40,000-triangle hero budget.
pub(crate) const ID_GLB_TRIANGLES: &str = "model3d.glb_triangles";
/// Warning ID when active scene / workspace `.glb` geometry exceeds the
/// 80,000-triangle 120 Hz mobile scene budget.
pub(crate) const ID_SCENE_TRIANGLES: &str = "model3d.scene_triangles";
/// Warning ID when a single `.glb` exceeds the 10 MiB file-size budget.
pub(crate) const ID_GLB_SIZE: &str = "model3d.glb_size";

/// CLI advisory metadata surfaced by `nux explain <id>` for `.glb` 120 Hz
/// budget warnings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BudgetAdvisoryKind {
    pub(crate) id: &'static str,
    pub(crate) rule: &'static str,
    pub(crate) fix: &'static str,
}

/// Every `.glb` 120 Hz budget advisory id emitted by `nux check` and `nux ask`.
pub(crate) const ADVISORIES: &[BudgetAdvisoryKind] = &[
    BudgetAdvisoryKind {
        id: ID_GLB_TRIANGLES,
        rule: "A single `.glb` hero model should stay at or below 40,000 triangles to keep 120 Hz mobile frame times smooth.",
        fix: "Decimate or simplify the `.glb` mesh to <= 40,000 triangles (hero budget; <= 80,000 triangles total per active 120 Hz scene).",
    },
    BudgetAdvisoryKind {
        id: ID_SCENE_TRIANGLES,
        rule: "Distinct referenced `.glb` models across a workspace are summed against the 80,000-triangle 120 Hz mobile active scene budget; keep concurrently rendered models at or below 80,000 triangles.",
        fix: "If multiple referenced `.glb` models render simultaneously in one active scene, decimate the largest models so concurrent geometry stays <= 80,000 triangles (<= 40,000 triangles per hero `.glb`).",
    },
    BudgetAdvisoryKind {
        id: ID_GLB_SIZE,
        rule: "A single `.glb` file should stay at or below 10 MiB (10,485,760 bytes) for fast mobile load and memory budgets.",
        fix: "Compress embedded textures (e.g. WebP/JPEG at 512-1024 px) and decimate geometry to keep the `.glb` <= 10 MiB.",
    },
];

/// Looks up one `.glb` budget advisory kind by its warning id.
pub(crate) fn advisory_kind_of(id: &str) -> Option<&'static BudgetAdvisoryKind> {
    ADVISORIES.iter().find(|kind| kind.id == id)
}

/// Maximum number of top contributing `.glb` models named inline in the
/// workspace scene-total advisory.
const MAX_NAMED_CONTRIBUTORS: usize = 5;
/// Shared `nux check` warning cap matching `primer_compile::limits::MAX_WARNINGS`.
const MAX_TOTAL_WARNINGS: usize = 20;

/// Structured budget advisory emitted by `nux ask <model.glb>` (text & JSON).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GlbBudgetWarning {
    pub(crate) id: &'static str,
    pub(crate) metric: &'static str,
    pub(crate) actual: u64,
    pub(crate) limit: u64,
    pub(crate) message: String,
    pub(crate) fix: String,
}

/// Measured geometry and file-size metadata for one distinct referenced `.glb`
/// model validated during `nux check`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InspectedGlb {
    pub(crate) path: String,
    /// Additional verified paths aliasing the same content-addressed
    /// `.nuxie/media/<sha256>.*` blob so `nuxie/media` step provenance is never
    /// lost when two path spellings share one verified digest.
    pub(crate) aliases: Vec<String>,
    pub(crate) triangles: usize,
    pub(crate) bytes: u64,
}

/// Counts total drawn vertices and triangles across all draws in `model`'s
/// default scene.
pub(crate) fn model_geometry_counts(model: &Model) -> (usize, usize) {
    let mut vertices = 0usize;
    let mut triangles = 0usize;
    for draw in &model.draws {
        if let Some(prim) = model
            .meshes
            .get(draw.mesh)
            .and_then(|mesh| mesh.primitives.get(draw.primitive))
        {
            vertices = vertices.saturating_add(prim.positions.len());
            triangles = triangles.saturating_add(prim.triangle_count());
        }
    }
    (vertices, triangles)
}

/// Evaluates single-model 120 Hz triangle and file-size advisories for
/// `nux ask`. Returns an empty vector when the model is within budget.
pub(crate) fn single_model_budget_warnings(triangles: usize, bytes: u64) -> Vec<GlbBudgetWarning> {
    let mut warnings = Vec::new();
    let tri_u64 = u64::try_from(triangles).unwrap_or(u64::MAX);
    let hero_str = format_grouped_u64(HERO_TRIANGLE_BUDGET as u64);
    let scene_str = format_grouped_u64(SCENE_TRIANGLE_BUDGET as u64);

    if triangles > SCENE_TRIANGLE_BUDGET {
        warnings.push(GlbBudgetWarning {
            id: ID_SCENE_TRIANGLES,
            metric: "triangles",
            actual: tri_u64,
            limit: SCENE_TRIANGLE_BUDGET as u64,
            message: format!(
                "{} triangles exceeds both the {hero_str}-triangle hero `.glb` budget and the {scene_str}-triangle 120 Hz mobile active scene budget on its own.",
                format_grouped_u64(tri_u64),
            ),
            fix: format!(
                "Decimate or split this model to <= {hero_str} triangles (hero budget) and keep total active scene geometry <= {scene_str} triangles at 120 Hz."
            ),
        });
    } else if triangles > HERO_TRIANGLE_BUDGET {
        warnings.push(GlbBudgetWarning {
            id: ID_GLB_TRIANGLES,
            metric: "triangles",
            actual: tri_u64,
            limit: HERO_TRIANGLE_BUDGET as u64,
            message: format!(
                "{} triangles exceeds the {hero_str}-triangle 120 Hz mobile hero `.glb` budget.",
                format_grouped_u64(tri_u64),
            ),
            fix: format!(
                "Decimate or simplify this model to <= {hero_str} triangles (hero budget; <= {scene_str} triangles total per active 120 Hz scene)."
            ),
        });
    }

    if bytes > MAX_GLB_ADVISORY_BYTES {
        warnings.push(GlbBudgetWarning {
            id: ID_GLB_SIZE,
            metric: "bytes",
            actual: bytes,
            limit: MAX_GLB_ADVISORY_BYTES,
            message: format!(
                "{} ({} bytes) exceeds the 10 MiB ({}-byte) 120 Hz mobile `.glb` file-size budget.",
                format_mib(bytes),
                format_grouped_u64(bytes),
                format_grouped_u64(MAX_GLB_ADVISORY_BYTES),
            ),
            fix: "Compress embedded textures (e.g. WebP/JPEG at 512-1024 px) and decimate geometry to keep the `.glb` <= 10 MiB.".to_owned(),
        });
    }

    warnings
}

fn whole_file_span() -> Span {
    Span::new(Pos::new(1, 1), Pos::new(1, 1))
}

fn matching_media_steps<'a>(glb: &InspectedGlb, media_steps: &'a [MediaStep]) -> Vec<&'a MediaStep> {
    let mut matches: Vec<&MediaStep> = media_steps
        .iter()
        .filter(|step| {
            step.kind == MediaKind::Model3d
                && step.chosen.is_some()
                && (step.address == glb.path
                    || glb.aliases.iter().any(|alias| alias == &step.address))
        })
        .collect();
    matches.sort_by(|a, b| {
        a.key
            .cmp(&b.key)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });
    matches
}

fn media_step_suffix(steps: &[&MediaStep]) -> String {
    let mut keys: Vec<&str> = Vec::new();
    let mut seen = BTreeSet::new();
    for step in steps {
        if !step.key.is_empty() && seen.insert(step.key.as_str()) {
            keys.push(step.key.as_str());
        }
    }
    if keys.is_empty() {
        String::new()
    } else {
        let formatted: Vec<String> = keys.into_iter().map(|key| format!("`{key}`")).collect();
        format!(" ({})", formatted.join(", "))
    }
}

fn media_step_places(steps: &[&MediaStep]) -> Vec<Place> {
    let mut places = Vec::new();
    let mut seen = BTreeSet::new();
    for step in steps {
        if step.file.is_empty() {
            continue;
        }
        let line = step.line.max(1);
        if seen.insert((step.file.as_str(), line, step.key.as_str())) {
            let file = step
                .file
                .strip_suffix(primer_folder::SOURCE)
                .unwrap_or(step.file.as_str())
                .to_owned();
            places.push(Place {
                file,
                at: Span::new(Pos::new(line, 1), Pos::new(line, 1)),
                note: format!("generated by `nuxie/media` step `{}`", step.key),
            });
        }
    }
    places
}

/// Builds non-blocking `nux check` [`Warning`] diagnostics for all distinct
/// referenced `.glb` assets in a workspace (per-asset hero triangle & file-size
/// checks plus the workspace summed `> 80,000`-triangle scene-total advisory).
pub(crate) fn workspace_budget_warnings(
    inspected: &[InspectedGlb],
    root_name: &str,
    media_steps: &[MediaStep],
) -> Vec<Warning> {
    if inspected.is_empty() {
        return Vec::new();
    }

    let mut by_path: Vec<&InspectedGlb> = inspected.iter().collect();
    by_path.sort_by(|a, b| a.path.cmp(&b.path));

    let hero_str = format_grouped_u64(HERO_TRIANGLE_BUDGET as u64);
    let scene_str = format_grouped_u64(SCENE_TRIANGLE_BUDGET as u64);
    let max_bytes_str = format_grouped_u64(MAX_GLB_ADVISORY_BYTES);

    let mut per_asset = Vec::new();
    for glb in &by_path {
        let steps = matching_media_steps(glb, media_steps);
        let step_suffix = media_step_suffix(&steps);
        let also = media_step_places(&steps);

        if glb.triangles > HERO_TRIANGLE_BUDGET {
            let tri_u64 = u64::try_from(glb.triangles).unwrap_or(u64::MAX);
            let tri_str = format_grouped_u64(tri_u64);
            let message = if glb.triangles > SCENE_TRIANGLE_BUDGET {
                format!(
                    "3D model `{}`{step_suffix} has {tri_str} triangles, exceeding both the {hero_str}-triangle hero budget and the {scene_str}-triangle 120 Hz mobile active scene budget on its own.",
                    glb.path,
                )
            } else {
                format!(
                    "3D model `{}`{step_suffix} has {tri_str} triangles, exceeding the {hero_str}-triangle 120 Hz mobile hero budget.",
                    glb.path,
                )
            };
            let fix = if glb.triangles > SCENE_TRIANGLE_BUDGET {
                format!(
                    "Decimate or split `{}` to <= {hero_str} triangles (hero budget) and keep total active scene geometry <= {scene_str} triangles at 120 Hz.",
                    glb.path,
                )
            } else {
                format!(
                    "Decimate or simplify `{}` to <= {hero_str} triangles (hero budget; <= {scene_str} triangles total per active 120 Hz scene).",
                    glb.path,
                )
            };
            per_asset.push(Warning {
                id: ID_GLB_TRIANGLES,
                file: glb.path.clone(),
                at: whole_file_span(),
                message,
                write: None,
                fix,
                also: also.clone(),
            });
        }

        if glb.bytes > MAX_GLB_ADVISORY_BYTES {
            per_asset.push(Warning {
                id: ID_GLB_SIZE,
                file: glb.path.clone(),
                at: whole_file_span(),
                message: format!(
                    "3D model `{}`{step_suffix} is {} ({} bytes), exceeding the 10 MiB ({max_bytes_str}-byte) 120 Hz mobile `.glb` file-size budget.",
                    glb.path,
                    format_mib(glb.bytes),
                    format_grouped_u64(glb.bytes),
                ),
                write: None,
                fix: format!(
                    "Compress embedded textures (e.g. WebP/JPEG at 512-1024 px) and decimate geometry in `{}` to keep it <= 10 MiB.",
                    glb.path,
                ),
                also,
            });
        }
    }

    let total_triangles = inspected.iter().fold(0u64, |acc, glb| {
        acc.saturating_add(u64::try_from(glb.triangles).unwrap_or(u64::MAX))
    });
    let mut contributors: Vec<&InspectedGlb> = inspected
        .iter()
        .filter(|glb| glb.triangles > 0)
        .collect();
    contributors.sort_by(|a, b| b.triangles.cmp(&a.triangles).then_with(|| a.path.cmp(&b.path)));

    if total_triangles > SCENE_TRIANGLE_BUDGET as u64 && contributors.len() > 1 {
        let mut named = Vec::new();
        let mut also = Vec::new();
        for glb in contributors.iter().take(MAX_NAMED_CONTRIBUTORS) {
            let tri_u64 = u64::try_from(glb.triangles).unwrap_or(u64::MAX);
            let tri_str = format_grouped_u64(tri_u64);
            let steps = matching_media_steps(glb, media_steps);
            let step_suffix = media_step_suffix(&steps);
            named.push(format!("`{}`{step_suffix} {tri_str}", glb.path));
            also.push(Place {
                file: glb.path.clone(),
                at: whole_file_span(),
                note: format!("{tri_str} triangles ({}){step_suffix}", format_mib(glb.bytes)),
            });
        }
        let omitted = contributors.len().saturating_sub(MAX_NAMED_CONTRIBUTORS);
        if omitted > 0 {
            named.push(format!("and {omitted} more"));
        }
        let root_file = root_name
            .strip_suffix(primer_folder::SOURCE)
            .unwrap_or(root_name)
            .to_owned();
        per_asset.push(Warning {
            id: ID_SCENE_TRIANGLES,
            file: root_file,
            at: whole_file_span(),
            message: format!(
                "Referenced `.glb` models across the workspace total {} triangles across {} distinct assets, exceeding the {scene_str}-triangle 120 Hz mobile active scene budget if shown together (top contributors: {}).",
                format_grouped_u64(total_triangles),
                contributors.len(),
                named.join(", "),
            ),
            write: None,
            fix: format!(
                "If multiple of these `.glb` models render simultaneously in one active scene, decimate the largest models so concurrent geometry stays <= {scene_str} triangles (<= {hero_str} triangles per hero `.glb`) for 120 Hz mobile."
            ),
            also,
        });
    }

    per_asset
}

fn is_priority_media_warning(id: &str) -> bool {
    id == "media.empty" || id == "media.unused_resource"
}

fn warning_order(a: &Warning, b: &Warning) -> std::cmp::Ordering {
    (
        a.file.as_str(),
        a.at.start,
        a.at.end,
        a.id,
        a.message.as_str(),
        a.fix.as_str(),
    )
        .cmp(&(
            b.file.as_str(),
            b.at.start,
            b.at.end,
            b.id,
            b.message.as_str(),
            b.fix.as_str(),
        ))
}

/// Appends GLB budget warnings onto `target` while enforcing the shared
/// [`MAX_TOTAL_WARNINGS`] (`20`) reporting cap, updating `target.more` with
/// any omitted entries, and restoring canonical `(file, pos, id)` warning
/// ordering matching `primer_compile::warnings::Warnings`.
///
/// Priority when total warnings exceed [`MAX_TOTAL_WARNINGS`]:
/// 1. Compiler media warnings (`media.empty`, `media.unused_resource`), matching
///    `primer_compile::warnings::listed` so Publish / `--strict-media` never
///    lose media diagnostics.
/// 2. Workspace `model3d.scene_triangles` summary, followed by per-asset GLB
///    budget warnings (`model3d.glb_triangles`, `model3d.glb_size`).
/// 3. Remaining compiler warnings in their original order.
pub(crate) fn append_budget_warnings(target: &mut Warnings, mut extra: Vec<Warning>) {
    if extra.is_empty() {
        return;
    }
    let combined = target.warnings.len().saturating_add(extra.len());
    if combined <= MAX_TOTAL_WARNINGS {
        target.warnings.extend(extra);
        target.warnings.sort_by(warning_order);
        return;
    }

    let existing = std::mem::take(&mut target.warnings);
    let mut priority_media = Vec::new();
    let mut other_compiler = Vec::new();
    for warning in existing {
        if is_priority_media_warning(warning.id) {
            priority_media.push(warning);
        } else {
            other_compiler.push(warning);
        }
    }

    let scene_warning = extra
        .iter()
        .position(|warning| warning.id == ID_SCENE_TRIANGLES)
        .map(|idx| extra.remove(idx));

    let mut remaining = MAX_TOTAL_WARNINGS;
    let keep_media = priority_media.len().min(remaining);
    remaining = remaining.saturating_sub(keep_media);

    let keep_scene = usize::from(scene_warning.is_some() && remaining > 0);
    remaining = remaining.saturating_sub(keep_scene);

    let keep_per_asset = extra.len().min(remaining);
    remaining = remaining.saturating_sub(keep_per_asset);

    let keep_other = other_compiler.len().min(remaining);

    let kept_total = keep_media
        .saturating_add(keep_scene)
        .saturating_add(keep_per_asset)
        .saturating_add(keep_other);
    let dropped = combined.saturating_sub(kept_total);
    target.more = target.more.saturating_add(dropped);

    priority_media.truncate(keep_media);
    other_compiler.truncate(keep_other);
    extra.truncate(keep_per_asset);

    target.warnings.extend(priority_media);
    target.warnings.extend(other_compiler);
    target.warnings.extend(extra);
    if keep_scene == 1
        && let Some(scene) = scene_warning
    {
        target.warnings.push(scene);
    }
    target.warnings.sort_by(warning_order);
}

/// Formats an integer with ASCII comma thousands separators (`40000` -> `"40,000"`).
pub(crate) fn format_grouped_u64(value: u64) -> String {
    let digits = value.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len.saturating_add(len / 3));
    for (idx, ch) in digits.chars().enumerate() {
        let remaining = len.saturating_sub(idx);
        if idx > 0 && remaining % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Formats a byte count as MiB with two decimal places using exact integer
/// rounding (`10_485_760` -> `"10.00 MiB"`).
pub(crate) fn format_mib(bytes: u64) -> String {
    const MIB: u128 = 1_048_576;
    let scaled = u128::from(bytes)
        .saturating_mul(100)
        .saturating_add(MIB / 2)
        / MIB;
    let whole = scaled / 100;
    let frac = scaled % 100;
    format!("{whole}.{frac:02} MiB")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    #[test]
    fn number_and_mib_formatting_is_exact() {
        assert_eq!(format_grouped_u64(0), "0");
        assert_eq!(format_grouped_u64(999), "999");
        assert_eq!(format_grouped_u64(1_000), "1,000");
        assert_eq!(format_grouped_u64(40_000), "40,000");
        assert_eq!(format_grouped_u64(80_000), "80,000");
        assert_eq!(format_grouped_u64(10_485_760), "10,485,760");

        assert_eq!(format_mib(0), "0.00 MiB");
        assert_eq!(format_mib(10_485_760), "10.00 MiB");
        assert_eq!(format_mib(11_010_048), "10.50 MiB");
    }

    #[test]
    fn single_model_budget_boundaries_are_exact() {
        // Exact boundary: <= 40,000 tris and <= 10 MiB produces zero warnings.
        assert!(single_model_budget_warnings(40_000, MAX_GLB_ADVISORY_BYTES).is_empty());

        // 40,001 tris triggers hero budget warning (limit 40,000).
        let hero = single_model_budget_warnings(40_001, 1024);
        assert_eq!(hero.len(), 1);
        assert_eq!(hero[0].id, ID_GLB_TRIANGLES);
        assert_eq!(hero[0].metric, "triangles");
        assert_eq!(hero[0].actual, 40_001);
        assert_eq!(hero[0].limit, 40_000);

        // 80,000 tris stays hero budget; 80,001 escalates to scene budget warning.
        let at_80k = single_model_budget_warnings(80_000, 1024);
        assert_eq!(at_80k.len(), 1);
        assert_eq!(at_80k[0].id, ID_GLB_TRIANGLES);

        let over_80k = single_model_budget_warnings(80_001, 1024);
        assert_eq!(over_80k.len(), 1);
        assert_eq!(over_80k[0].id, ID_SCENE_TRIANGLES);
        assert_eq!(over_80k[0].actual, 80_001);
        assert_eq!(over_80k[0].limit, 80_000);
        assert!(over_80k[0].message.contains("40,000"));
        assert!(over_80k[0].message.contains("80,000"));

        // 10 MiB + 1 byte triggers file-size advisory cleanly.
        let over_size = single_model_budget_warnings(1_000, MAX_GLB_ADVISORY_BYTES + 1);
        assert_eq!(over_size.len(), 1);
        assert_eq!(over_size[0].id, ID_GLB_SIZE);
        assert_eq!(over_size[0].metric, "bytes");
        assert_eq!(over_size[0].actual, MAX_GLB_ADVISORY_BYTES + 1);
        assert_eq!(over_size[0].limit, MAX_GLB_ADVISORY_BYTES);

        // Both triangles and size exceeded emits two distinct warnings.
        let both = single_model_budget_warnings(57_000, MAX_GLB_ADVISORY_BYTES + 1024);
        assert_eq!(both.len(), 2);
        assert_eq!(both[0].id, ID_GLB_TRIANGLES);
        assert_eq!(both[1].id, ID_GLB_SIZE);
    }

    #[test]
    fn workspace_budget_aggregates_multi_model_contributors_and_caps_overflow() {
        // Three 30K-tri models -> 0 per-asset warnings, 1 workspace scene-total warning.
        let models = vec![
            InspectedGlb { path: "models/c.glb".to_owned(), aliases: Vec::new(), triangles: 25_000, bytes: 200_000 },
            InspectedGlb { path: "models/a.glb".to_owned(), aliases: Vec::new(), triangles: 35_000, bytes: 300_000 },
            InspectedGlb { path: "models/b.glb".to_owned(), aliases: Vec::new(), triangles: 30_000, bytes: 250_000 },
        ];
        let warnings = workspace_budget_warnings(&models, "main", &[]);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].id, ID_SCENE_TRIANGLES);
        assert_eq!(warnings[0].file, "main");
        assert!(warnings[0].message.contains("90,000 triangles across 3 distinct assets"));
        assert!(warnings[0].message.contains("if shown together"));
        // Ordered descending by triangles: a (35k), b (30k), c (25k).
        let pos_a = warnings[0].message.find("models/a.glb").unwrap();
        let pos_b = warnings[0].message.find("models/b.glb").unwrap();
        let pos_c = warnings[0].message.find("models/c.glb").unwrap();
        assert!(pos_a < pos_b && pos_b < pos_c, "{}", warnings[0].message);
        assert_eq!(warnings[0].also.len(), 3);

        // Single 90K-tri model -> 1 per-asset warning mentioning both 40K and 80K (no redundant 2nd warning).
        let single_heavy = vec![InspectedGlb {
            path: "models/heavy.glb".to_owned(),
            aliases: Vec::new(),
            triangles: 90_000,
            bytes: 500_000,
        }];
        let single_warnings = workspace_budget_warnings(&single_heavy, "main", &[]);
        assert_eq!(single_warnings.len(), 1);
        assert_eq!(single_warnings[0].id, ID_GLB_TRIANGLES);
        assert!(single_warnings[0].message.contains("40,000"));
        assert!(single_warnings[0].message.contains("80,000"));

        // Overflow cap preserves scene warning, restores canonical ordering, and accounts for dropped entries in `more`.
        let many: Vec<InspectedGlb> = (0..25)
            .map(|i| InspectedGlb {
                path: format!("models/m_{i:02}.glb"),
                aliases: Vec::new(),
                triangles: 45_000,
                bytes: 100_000,
            })
            .collect();
        let extra = workspace_budget_warnings(&many, "main", &[]);
        assert_eq!(extra.len(), 26); // 25 per-asset + 1 scene total
        let mut merged = Warnings::default();
        append_budget_warnings(&mut merged, extra);
        assert_eq!(merged.warnings.len(), MAX_TOTAL_WARNINGS);
        assert_eq!(merged.more, 6);
        assert_eq!(merged.warnings[0].id, ID_SCENE_TRIANGLES); // "main" sorts before "models/*"
        assert!(merged.warnings.windows(2).all(|w| warning_order(&w[0], &w[1]).is_le()));
    }

    #[test]
    fn append_budget_warnings_enforces_combined_20_cap_and_media_priority() {
        let dummy = |id: &'static str, file: &str| Warning {
            id,
            file: file.to_owned(),
            at: whole_file_span(),
            message: "msg".to_owned(),
            write: None,
            fix: "fix".to_owned(),
            also: Vec::new(),
        };

        // 1. 20 existing `unused.component` (+ 3 in `more`) + 1 GLB warning -> capped at 20, `more == 4`,
        //    the GLB warning is kept, and retained warnings are sorted by canonical `(file, pos, id)` order.
        let mut with_unused = Warnings {
            warnings: (0..20).map(|i| dummy("unused.component", &format!("f{i:02}"))).collect(),
            more: 3,
        };
        append_budget_warnings(&mut with_unused, vec![dummy(ID_GLB_TRIANGLES, "assets/hero.glb")]);
        assert_eq!(with_unused.warnings.len(), MAX_TOTAL_WARNINGS);
        assert_eq!(with_unused.more, 4);
        assert_eq!(with_unused.warnings[0].id, ID_GLB_TRIANGLES);
        assert!(with_unused.warnings.windows(2).all(|w| warning_order(&w[0], &w[1]).is_le()));

        // 2. 20 existing `media.unused_resource` (+ 4 in `more`) + 1 GLB warning -> media priority wins,
        //    all 20 media warnings stay, GLB warning rolls into `more` (`more == 5`).
        let mut with_media = Warnings {
            warnings: (0..20)
                .map(|i| dummy("media.unused_resource", &format!("m{i:02}")))
                .collect(),
            more: 4,
        };
        append_budget_warnings(&mut with_media, vec![dummy(ID_GLB_TRIANGLES, "assets/hero.glb")]);
        assert_eq!(with_media.warnings.len(), MAX_TOTAL_WARNINGS);
        assert_eq!(with_media.more, 5);
        assert!(with_media.warnings.iter().all(|w| w.id == "media.unused_resource"));
    }

    #[test]
    fn unresolved_media_step_is_not_attributed_to_user_supplied_glb_and_aliases_preserve_provenance() {
        let unresolved_step = MediaStep {
            kind: MediaKind::Model3d,
            key: "hero/mesh".to_owned(),
            resource: "hero".to_owned(),
            step: Some("mesh".to_owned()),
            call: "compass()".to_owned(),
            file: "media".to_owned(),
            line: 4,
            model: "tripo3d/h3.1/text-to-3d".to_owned(),
            prompt: Some("brass compass".to_owned()),
            settings: std::collections::BTreeMap::new(),
            references: Vec::new(),
            recipe: "0".repeat(64),
            revision: "1".repeat(64),
            address: "media/hero/mesh.glb".to_owned(),
            poster: None,
            poster_width: 0,
            poster_height: 0,
            poster_bytes: 0,
            width: 0,
            height: 0,
            seconds: 0.0,
            chosen: None,
            bytes: 0,
        };
        let inspected = vec![InspectedGlb {
            path: "media/hero/mesh.glb".to_owned(),
            aliases: Vec::new(),
            triangles: 44_000,
            bytes: 200_000,
        }];
        let warnings =
            workspace_budget_warnings(&inspected, "main", std::slice::from_ref(&unresolved_step));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].id, ID_GLB_TRIANGLES);
        assert!(!warnings[0].message.contains("(`hero/mesh`)"), "{}", warnings[0].message);
        assert!(warnings[0].also.is_empty(), "{:?}", warnings[0].also);

        // Verified alias preserves resolved `nuxie/media` step provenance even if uppercase path was seen first.
        let hash = "a".repeat(64);
        let lower_path = format!(".nuxie/media/{hash}.glb");
        let upper_path = format!(".nuxie/media/{hash}.GLB");
        let resolved_step = MediaStep {
            address: lower_path.clone(),
            chosen: Some(format!("sha256:{hash}")),
            ..unresolved_step
        };
        let aliased = vec![InspectedGlb {
            path: upper_path,
            aliases: vec![lower_path],
            triangles: 44_000,
            bytes: 200_000,
        }];
        let alias_warnings = workspace_budget_warnings(&aliased, "main", &[resolved_step]);
        assert_eq!(alias_warnings.len(), 1);
        assert!(alias_warnings[0].message.contains("(`hero/mesh`)"), "{}", alias_warnings[0].message);
        assert_eq!(alias_warnings[0].also.len(), 1);
        assert_eq!(alias_warnings[0].also[0].file, "media");
    }
}
