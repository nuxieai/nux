//! Compiler-driven multi-pass auto-fixer (`nux fix`).
//!
//! Runs `primer-compile` on an in-memory Primer folder, collects every
//! machine-applicable [`Edit`] attached to compiler refusals (and warnings when
//! enabled), applies non-overlapping edits per file via
//! [`apply_edits_best_effort`], and repeats up to `max_passes` until clean or
//! no further machine-applicable edits exist.

use std::collections::BTreeMap;

use primer_compile::refusals::Refused;
use primer_compile::{
    Asset, CatalogSpec, CheckOptions, Drawing, ExternalPackages, Header, HostFeatures,
    ResolvedMedia, check_with_options, emit_with_warnings,
};
use primer_plan::AdmissionBudget;

use crate::codemod::FileChange;
use crate::patch::{FileEdit, apply_edits_best_effort};

/// Default upper bound on fix iterations to guarantee termination even if a
/// diagnostic edit ever oscillates.
pub const DEFAULT_MAX_FIX_PASSES: usize = 4;

/// Configuration for [`fix_folder`].
pub struct FixOptions<'a> {
    /// Root module name without `.pr` (usually `"main"`).
    pub root: &'a str,
    /// Maximum fix-and-recheck passes (clamped to at least 1).
    pub max_passes: usize,
    /// Whether to also apply machine-applicable `write: Option<Edit>` fixes
    /// from compiler warnings once the folder checks clean.
    pub include_warnings: bool,
    pub assets: &'a [Asset<'a>],
    pub drawings: &'a [Drawing<'a>],
    pub media: &'a [ResolvedMedia<'a>],
    pub external: ExternalPackages<'a>,
    pub catalog: CatalogSpec<'a>,
    pub budget: AdmissionBudget,
    pub host_features: HostFeatures<'a>,
    pub targets: &'a [&'a str],
    pub declared_capabilities: Option<&'a [&'a str]>,
}

impl Default for FixOptions<'static> {
    fn default() -> Self {
        Self {
            root: "main",
            max_passes: DEFAULT_MAX_FIX_PASSES,
            include_warnings: true,
            assets: &[],
            drawings: &[],
            media: &[],
            external: ExternalPackages::default(),
            catalog: CatalogSpec::HOSTED,
            budget: AdmissionBudget::Mobile,
            host_features: HostFeatures::default(),
            targets: &[],
            declared_capabilities: None,
        }
    }
}

/// Result of running [`fix_folder`].
#[derive(Debug, Clone)]
pub struct FixReport {
    /// Only files whose contents actually changed, sorted by path.
    pub files: Vec<FileChange>,
    /// Number of check/apply passes executed.
    pub passes: usize,
    /// Total number of edits applied across all passes and files.
    pub total_edits: usize,
    /// Remaining refusals after the final pass (0 when clean).
    pub remaining_refusals: usize,
    /// Remaining warnings after the final pass.
    pub remaining_warnings: usize,
    /// Final compiler [`Refused`] payload when unfixable refusals remain.
    pub still_refused: Option<Refused>,
}

impl FixReport {
    /// Whether the folder compiles cleanly after fixing.
    pub fn is_clean(&self) -> bool {
        self.still_refused.is_none()
    }
}

const FIX_HEADER: Header<'static> = Header { app: "app", experience: "fix", version: 1 };

/// Runs multi-pass compiler-driven auto-fixes against `files` (`(rel_path, source)`).
pub fn fix_folder(files: &[(String, String)], options: &FixOptions<'_>) -> FixReport {
    let max_passes = options.max_passes.max(1);
    let originals: BTreeMap<String, String> = files.iter().cloned().collect();
    let mut current: Vec<(String, String)> = files.to_vec();
    let mut applied_per_file: BTreeMap<String, (usize, Vec<String>)> = BTreeMap::new();
    let mut passes = 0usize;
    let mut total_edits = 0usize;
    let mut still_refused: Option<Refused> = None;
    let mut remaining_warnings = 0usize;

    for _ in 0..max_passes {
        passes = passes.saturating_add(1);
        let handed: Vec<(&str, &str)> = current
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect();

        let check_opts = CheckOptions {
            assets: options.assets,
            drawings: options.drawings,
            media: options.media,
            external: options.external,
            catalog: options.catalog,
            budget: options.budget,
            host_features: options.host_features,
            targets: options.targets,
            declared_capabilities: options.declared_capabilities,
            verify_edits: true,
            preview_empty_root: false,
        };

        let mut edits_by_file: BTreeMap<String, Vec<FileEdit>> = BTreeMap::new();

        match check_with_options(&handed, check_opts, options.root) {
            Err(refused) => {
                for refusal in &refused.refusals {
                    let Some(edit) = &refusal.write else {
                        continue;
                    };
                    if let Some(target_path) = resolve_file_path(&current, &refusal.file) {
                        edits_by_file
                            .entry(target_path)
                            .or_default()
                            .push(FileEdit::from(edit).with_label(refusal.id));
                    }
                }
                still_refused = Some(refused);
                remaining_warnings = 0;
            }
            Ok(checked) => {
                still_refused = None;
                if options.include_warnings {
                    let (emit_result, warnings) =
                        emit_with_warnings(&checked, &handed, &FIX_HEADER);
                    if let Err(refused) = emit_result {
                        still_refused = Some(refused);
                        remaining_warnings = 0;
                    } else {
                        remaining_warnings = warnings
                            .warnings
                            .len()
                            .saturating_add(warnings.more);
                        for warning in &warnings.warnings {
                            let Some(edit) = &warning.write else {
                                continue;
                            };
                            if let Some(target_path) = resolve_file_path(&current, &warning.file) {
                                edits_by_file
                                    .entry(target_path)
                                    .or_default()
                                    .push(FileEdit::from(edit).with_label(warning.id));
                            }
                        }
                    }
                } else {
                    remaining_warnings = 0;
                }
            }
        }

        if edits_by_file.is_empty() {
            break;
        }

        let mut pass_edits = 0usize;
        for (path, text) in &mut current {
            let Some(file_edits) = edits_by_file.get(path) else {
                continue;
            };
            let outcome = apply_edits_best_effort(text, file_edits);
            if outcome.changed {
                *text = outcome.text;
                pass_edits = pass_edits.saturating_add(outcome.applied);
                total_edits = total_edits.saturating_add(outcome.applied);
                let entry = applied_per_file.entry(path.clone()).or_default();
                entry.0 = entry.0.saturating_add(outcome.applied);
                entry.1.extend(outcome.applied_labels);
            }
        }

        if pass_edits == 0 {
            break;
        }
    }

    // One final status check when the last pass mutated files so `still_refused`
    // and `remaining_warnings` accurately reflect the post-fix state.
    if total_edits > 0 {
        let handed: Vec<(&str, &str)> = current
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect();
        let check_opts = CheckOptions {
            assets: options.assets,
            drawings: options.drawings,
            media: options.media,
            external: options.external,
            catalog: options.catalog,
            budget: options.budget,
            host_features: options.host_features,
            targets: options.targets,
            declared_capabilities: options.declared_capabilities,
            verify_edits: false,
            preview_empty_root: false,
        };
        match check_with_options(&handed, check_opts, options.root) {
            Err(refused) => {
                still_refused = Some(refused);
                remaining_warnings = 0;
            }
            Ok(checked) => {
                still_refused = None;
                if options.include_warnings {
                    let (emit_result, warnings) =
                        emit_with_warnings(&checked, &handed, &FIX_HEADER);
                    if let Err(refused) = emit_result {
                        still_refused = Some(refused);
                        remaining_warnings = 0;
                    } else {
                        remaining_warnings = warnings
                            .warnings
                            .len()
                            .saturating_add(warnings.more);
                    }
                } else {
                    remaining_warnings = 0;
                }
            }
        }
    }

    let mut changed_files = Vec::new();
    for (path, after) in current {
        let Some(before) = originals.get(&path) else {
            continue;
        };
        if before != &after {
            let (edits_applied, labels) = applied_per_file
                .remove(&path)
                .unwrap_or_else(|| (0, Vec::new()));
            changed_files.push(FileChange {
                path,
                before: before.clone(),
                after,
                edits_applied,
                labels,
            });
        }
    }
    changed_files.sort_by(|a, b| a.path.cmp(&b.path));

    let remaining_refusals = still_refused.as_ref().map_or(0, |r| {
        r.refusals
            .len()
            .saturating_add(r.faults.len())
            .saturating_add(r.more)
    });

    FixReport {
        files: changed_files,
        passes,
        total_edits,
        remaining_refusals,
        remaining_warnings,
        still_refused,
    }
}

fn resolve_file_path(files: &[(String, String)], compiler_file: &str) -> Option<String> {
    if files.iter().any(|(path, _)| path == compiler_file) {
        return Some(compiler_file.to_owned());
    }
    let with_ext = format!("{compiler_file}.pr");
    if files.iter().any(|(path, _)| path == &with_ext) {
        return Some(with_ext);
    }
    None
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    const VALID_EXPERIENCE: &str = "\
routes nav
  home \"/\"

event client started()

theme
  ink = \"light-dark(#111111, #EEEEEE)\"

component Main
  on started
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    text \"Hello\" color=\"ink\"
";

    #[test]
    fn fixes_foreign_comments_and_dark_word_until_clean() {
        let broken = "\
-- old lua comment
routes nav
  home \"/\"

event client started()

theme
  ink = #111111 dark #EEEEEE

component Main
  on started
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    text \"Hello\" color=\"ink\"
";
        let files = vec![("main.pr".to_owned(), broken.to_owned())];
        let report = fix_folder(&files, &FixOptions::default());
        assert!(report.is_clean(), "still refused: {:?}", report.still_refused);
        assert_eq!(report.files.len(), 1);
        assert!(report.total_edits >= 2);
        assert!(report.files[0].after.starts_with("// old lua comment\n"));
        assert!(
            report.files[0]
                .after
                .contains("ink = \"light-dark(#111111, #EEEEEE)\"")
        );
    }

    #[test]
    fn clean_program_produces_zero_changes() {
        let files = vec![("main.pr".to_owned(), VALID_EXPERIENCE.to_owned())];
        let report = fix_folder(&files, &FixOptions::default());
        assert!(report.is_clean(), "still refused: {:?}", report.still_refused);
        assert!(report.files.is_empty());
        assert_eq!(report.total_edits, 0);
    }
}
