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
    let mut current: Vec<(String, String)> = files.to_vec();
    let mut applied_per_index: BTreeMap<usize, (usize, Vec<String>)> = BTreeMap::new();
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
            collect_redundant_some: false,
            library_package: None,
            library_exports: None,
            collect_refs: false,
        };

        let mut edits_by_index: BTreeMap<usize, Vec<FileEdit>> = BTreeMap::new();

        match check_with_options(&handed, check_opts, options.root) {
            Err(refused) => {
                for refusal in &refused.refusals {
                    let Some(edit) = &refusal.write else {
                        continue;
                    };
                    if let Some(target_idx) = resolve_file_index(&current, &refusal.file) {
                        edits_by_index
                            .entry(target_idx)
                            .or_default()
                            .push(FileEdit::from(edit).with_label(refusal.id));
                    }
                }
                still_refused = Some(refused);
                remaining_warnings = 0;
            }
            Ok(checked) => {
                // Always run emission so emission refusals (such as
                // `template.not_text`) are caught even when `--no-warnings`
                // disables warning fixes.
                let (emit_result, warnings) =
                    emit_with_warnings(&checked, &handed, &FIX_HEADER);
                match emit_result {
                    Err(refused) => {
                        for refusal in &refused.refusals {
                            let Some(edit) = &refusal.write else {
                                continue;
                            };
                            if let Some(target_idx) = resolve_file_index(&current, &refusal.file) {
                                edits_by_index
                                    .entry(target_idx)
                                    .or_default()
                                    .push(FileEdit::from(edit).with_label(refusal.id));
                            }
                        }
                        still_refused = Some(refused);
                        remaining_warnings = 0;
                    }
                    Ok(_) => {
                        still_refused = None;
                        if options.include_warnings {
                            remaining_warnings = warnings
                                .warnings
                                .len()
                                .saturating_add(warnings.more);
                            for warning in &warnings.warnings {
                                let Some(edit) = &warning.write else {
                                    continue;
                                };
                                if let Some(target_idx) =
                                    resolve_file_index(&current, &warning.file)
                                {
                                    edits_by_index
                                        .entry(target_idx)
                                        .or_default()
                                        .push(FileEdit::from(edit).with_label(warning.id));
                                }
                            }
                        } else {
                            remaining_warnings = 0;
                        }
                    }
                }
            }
        }

        if edits_by_index.is_empty() {
            break;
        }

        let mut pass_edits = 0usize;
        for (idx, (_, text)) in current.iter_mut().enumerate() {
            let Some(file_edits) = edits_by_index.get(&idx) else {
                continue;
            };
            let outcome = apply_edits_best_effort(text, file_edits);
            if outcome.changed {
                *text = outcome.text;
                pass_edits = pass_edits.saturating_add(outcome.applied);
                total_edits = total_edits.saturating_add(outcome.applied);
                let entry = applied_per_index.entry(idx).or_default();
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
            collect_redundant_some: false,
            library_package: None,
            library_exports: None,
            collect_refs: false,
        };
        match check_with_options(&handed, check_opts, options.root) {
            Err(refused) => {
                still_refused = Some(refused);
                remaining_warnings = 0;
            }
            Ok(checked) => {
                let (emit_result, warnings) =
                    emit_with_warnings(&checked, &handed, &FIX_HEADER);
                match emit_result {
                    Err(refused) => {
                        still_refused = Some(refused);
                        remaining_warnings = 0;
                    }
                    Ok(_) => {
                        still_refused = None;
                        remaining_warnings = if options.include_warnings {
                            warnings
                                .warnings
                                .len()
                                .saturating_add(warnings.more)
                        } else {
                            0
                        };
                    }
                }
            }
        }
    }

    let mut changed_files = Vec::new();
    for (index, (path, after)) in current.into_iter().enumerate() {
        let Some((_, before)) = files.get(index) else {
            continue;
        };
        if before != &after {
            let (edits_applied, labels) = applied_per_index
                .remove(&index)
                .unwrap_or_else(|| (0, Vec::new()));
            changed_files.push(FileChange {
                index,
                path,
                before: before.clone(),
                after,
                edits_applied,
                labels,
            });
        }
    }
    changed_files.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.index.cmp(&b.index)));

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

/// Resolves a compiler module name (`refusal.file` / `warning.file`, which
/// omits the trailing `.pr` extension) strictly against the compiler-normalized
/// stems of `files`, returning `None` if zero or multiple files match.
fn resolve_file_index(files: &[(String, String)], compiler_file: &str) -> Option<usize> {
    let mut matches = files.iter().enumerate().filter(|(_, (path, _))| {
        let stem = path.strip_suffix(".pr").unwrap_or(path.as_str());
        stem == compiler_file
    });
    let (first_idx, _) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some(first_idx)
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

    #[test]
    fn resolves_module_stems_without_corrupting_main_when_main_pr_pr_exists() {
        let files = vec![
            ("main.pr".to_owned(), VALID_EXPERIENCE.to_owned()),
            (
                "main.pr.pr".to_owned(),
                "-- note\ncomponent Helper\n  view\n    text \"h\"\n".to_owned(),
            ),
        ];
        let report = fix_folder(&files, &FixOptions::default());
        assert!(report.is_clean(), "still refused: {:?}", report.still_refused);
        assert_eq!(report.files.len(), 1);
        assert_eq!(report.files[0].path, "main.pr.pr");
        assert!(report.files[0].after.starts_with("// note\n"));
    }

    #[test]
    fn no_warnings_still_catches_emission_refusals() {
        // Template interpolating a boolean passes check_with_options and fails emission.
        let src = "\
routes nav
  home \"/\"

event client started()

component Main
  state flag = true

  on started
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home(flag=flag)

component Home
  props
    flag: boolean
  view
    text `flag is ${flag}`
";
        let files = vec![("main.pr".to_owned(), src.to_owned())];
        let opts = FixOptions { include_warnings: false, ..FixOptions::default() };
        let report = fix_folder(&files, &opts);
        assert!(!report.is_clean(), "emission refusal must fail even with include_warnings=false");
        assert!(report.remaining_refusals > 0);
    }
}
