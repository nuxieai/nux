//! Unified verification report (`nux check <folder> --full [--json] [--against <baseline>]`).
//!
//! Runs a single-pass verification pipeline over one loaded Primer folder:
//! 1. Read-only in-memory formatting check (`primer_fmt::check_formatted`) on
//!    all loaded `.pr` sources (zero disk writes; runs even when compile fails).
//! 2. Single compilation via [`primer_folder::compile_with_options_and_checked`]
//!    (plus GLB validation and optional `--strict-media` checks), preserving
//!    `Checked` so `--against <baseline>` never double-checks the target folder.
//! 3. Single execution of stories (`kind != "take"`) and takes (`kind == "take"`),
//!    strictly partitioned and never double-counted.
//! 4. Bounded failure-path exploration via
//!    [`nux_standalone_harness::explore_folder_with_replayer`].
//! 5. Optional semantic diff against `--against <baseline>` via
//!    [`primer_compile::diff::diff_programs`].

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};

use nux_standalone_harness::{
    ExploreCoverageGap, ExploreFinding, ExploreFindingKind, ExploreOptions, ExploreReport,
    ExploreSeverity, explore_folder_with_replayer, synthetic_repro_path,
};
use primer_compile::diff::{SemanticDiff, diff_programs};
use primer_compile::refusals::Refused;
use primer_compile::warnings::{self, Warnings};
use primer_compile::{
    Asset, MediaStep, MediaSummaryRow, ResolvedMedia, ServerReadGroup, SvgMetrics,
    UnusedComponent, UnusedMediaResource, format_server_read_advisories_text, json_string,
    server_read_groups_json,
};
use primer_folder::{
    AdmissionBudget, CatalogSpec, CompileOptions, Compiled, Folder, HostFeatures, MEDIA_LOCK_PATH,
    ROOT, SOURCE, TestRunner, Tested, files_sha256, media_video_poster_hash,
};
use primer_plan::PLAN_FORMAT_VERSION;

use crate::check::{
    HEADER, Loaded, LoadedLibraries, OwnedResolvedMedia, ensure_folder,
    inspect_and_validate_model3d_assets, label, load_excluding, load_external_libraries,
    load_resolved_media, resolve_source_file,
};
use crate::glb_budget::{append_budget_warnings, workspace_budget_warnings};
use crate::manifest_config::{ProjectKind, TargetPlatform, load_project_config};
use crate::said::{self, Said};
use crate::tested::{MissingMedia, media_kind_name, test_result_json, write_media_step_json};
use crate::{CLEAN, REFUSED, WRONG, lossy};

/// Report schema version emitted by `nux check --full --json`.
pub(crate) const REPORT_VERSION: u32 = 1;

/// Options specific to `nux check --full`.
#[derive(Debug, Clone)]
pub(crate) struct FullOptions {
    pub(crate) against: Option<PathBuf>,
    pub(crate) explore: ExploreOptions,
    pub(crate) min_severity: ExploreSeverity,
    pub(crate) fail_on_explore: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StageStatus {
    Clean,
    Changed,
    Failed,
    Blocked,
    Omitted,
    Truncated,
}

impl StageStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Changed => "changed",
            Self::Failed => "failed",
            Self::Blocked => "blocked",
            Self::Omitted => "omitted",
            Self::Truncated => "truncated",
        }
    }
}

struct FormatStage {
    status: StageStatus,
    files_scanned: usize,
    changed: Vec<String>,
}

enum CompileStage {
    Failed {
        refused: Refused,
    },
    Built {
        status: StageStatus,
        warnings: Warnings,
        media: Vec<MediaSummaryRow>,
        media_steps: Vec<MediaStep>,
        missing_media: Vec<MissingMedia>,
        unused_media_resources: Vec<UnusedMediaResource>,
        unused_components: Vec<UnusedComponent>,
        server_read_advisories: Vec<ServerReadGroup>,
        svg_metrics: SvgMetrics,
    },
}

struct TestBucket {
    status: StageStatus,
    tests: Vec<Tested>,
    passed: usize,
    failed: usize,
    filter_matched_none: bool,
}

struct GroupedFinding {
    group_key: String,
    category: &'static str,
    severity: &'static str,
    kind: &'static str,
    finding_indices: Vec<usize>,
}

struct ExploreStage {
    status: StageStatus,
    report: Option<ExploreReport>,
    grouped: Vec<GroupedFinding>,
}

enum DiffStage {
    Omitted,
    Blocked { baseline: Option<String> },
    Evaluated { status: StageStatus, baseline: String, diff: SemanticDiff },
    CommandFailed { baseline: String, saids: Vec<Said> },
    CompileFailed { baseline: String, refused: Refused, files: Vec<(String, String)>, library_files: Vec<(String, String)> },
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_full(
    loaded: Loaded,
    libraries: LoadedLibraries,
    folder: &Path,
    root_name: &str,
    root_override: Option<&str>,
    cli_libs: &[(String, PathBuf)],
    platform: Option<TargetPlatform>,
    catalog: CatalogSpec<'_>,
    budget: AdmissionBudget,
    allow_hatches: bool,
    host_modules: &[String],
    targets: &[String],
    declared_capabilities: Option<&[String]>,
    json: bool,
    filter: Option<&str>,
    strict_media: bool,
    full: FullOptions,
    runner: &dyn TestRunner,
    out: &mut dyn Write,
) -> i32 {
    let Loaded { files, assets } = loaded;
    let input_digest = files_sha256(&files);

    // 1. Read-only in-memory formatting check across loaded `.pr` files (runs
    //    even if compilation fails; never writes to disk).
    let format_stage = check_format_in_memory(&files);

    // 2. Single target compilation returning `(Compiled, Option<Checked>)`.
    let handed: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let rows: Vec<Asset<'_>> = assets
        .iter()
        .map(|(path, kind, bytes)| Asset {
            path: path.as_str(),
            kind: *kind,
            bytes: *bytes,
        })
        .collect();
    let owned_media = load_resolved_media(folder, &assets);
    let resolved_media: Vec<ResolvedMedia<'_>> = owned_media
        .iter()
        .map(OwnedResolvedMedia::as_resolved)
        .collect();
    let drawings = crate::symbols::symbol_drawings();
    let pkg_buffers = libraries.graph.buffers();
    let borrowed_pkgs = pkg_buffers.build(&libraries.graph);
    let external = borrowed_pkgs.as_external_packages();
    let module_tags: Vec<&str> = host_modules.iter().map(String::as_str).collect();
    let target_refs: Vec<&str> = targets.iter().map(String::as_str).collect();
    let cap_refs_storage: Option<Vec<&str>> = declared_capabilities
        .map(|caps| caps.iter().map(String::as_str).collect());
    let cap_refs = cap_refs_storage.as_deref();
    let host_features = HostFeatures {
        allow_hatches,
        allow_host_modules: !module_tags.is_empty(),
        host_modules: &module_tags,
    };
    let folder_input = Folder {
        root: root_name,
        header: HEADER,
        files: &handed,
        assets: &rows,
        drawings: &drawings,
    };

    let (compiled_target, target_checked) = primer_folder::compile_with_options_and_checked(
        &folder_input,
        CompileOptions {
            media: &resolved_media,
            packages: external,
            catalog,
            budget,
            host_features,
            targets: &target_refs,
            declared_capabilities: cap_refs,
            library_package: None,
            library_exports: None,
        },
    );

    let baseline_display = full
        .against
        .as_ref()
        .map(|p| lossy(p.as_os_str()));

    let (compile_stage, stories_stage, takes_stage, explore_stage, diff_stage) =
        match compiled_target {
            Compiled::Refused(refused) => (
                CompileStage::Failed { refused },
                TestBucket {
                    status: StageStatus::Blocked,
                    tests: Vec::new(),
                    passed: 0,
                    failed: 0,
                    filter_matched_none: false,
                },
                TestBucket {
                    status: StageStatus::Blocked,
                    tests: Vec::new(),
                    passed: 0,
                    failed: 0,
                    filter_matched_none: false,
                },
                ExploreStage {
                    status: StageStatus::Blocked,
                    report: None,
                    grouped: Vec::new(),
                },
                DiffStage::Blocked {
                    baseline: baseline_display.clone(),
                },
            ),
            Compiled::Built(built) => match inspect_and_validate_model3d_assets(folder, Some(&libraries), &built, &assets) {
                Err(refused) => (
                    CompileStage::Failed { refused },
                    TestBucket {
                        status: StageStatus::Blocked,
                        tests: Vec::new(),
                        passed: 0,
                        failed: 0,
                        filter_matched_none: false,
                    },
                    TestBucket {
                        status: StageStatus::Blocked,
                        tests: Vec::new(),
                        passed: 0,
                        failed: 0,
                        filter_matched_none: false,
                    },
                    ExploreStage {
                        status: StageStatus::Blocked,
                        report: None,
                        grouped: Vec::new(),
                    },
                    DiffStage::Blocked {
                        baseline: baseline_display.clone(),
                    },
                ),
                Ok(inspected_glbs) => {
                    let glb_budget_warnings =
                        workspace_budget_warnings(&inspected_glbs, root_name, &built.media_steps);
                    let media_summary = built.media_summary.clone();
                    let media_steps: Vec<MediaStep> = built
                        .media_steps
                        .iter()
                        .cloned()
                        .map(|mut step| {
                            step.file = resolve_source_file(&files, &step.file);
                            step
                        })
                        .collect();
                    let unused_media_resources: Vec<UnusedMediaResource> = built
                        .unused_media_resources
                        .iter()
                        .cloned()
                        .map(|mut item| {
                            item.file = resolve_source_file(&files, &item.file);
                            item
                        })
                        .collect();
                    let unused_components: Vec<UnusedComponent> = built
                        .unused_components
                        .iter()
                        .cloned()
                        .map(|mut item| {
                            item.file = resolve_source_file(&files, &item.file);
                            item
                        })
                        .collect();
                    let server_read_advisories: Vec<ServerReadGroup> = built
                        .server_read_advisories
                        .iter()
                        .cloned()
                        .map(|mut group| {
                            group.file = resolve_source_file(&files, &group.file);
                            group
                        })
                        .collect();
                    let svg_metrics = built.svg_metrics;
                    let missing_media = collect_missing_media(
                        strict_media,
                        &media_steps,
                        &built,
                        &owned_media,
                    );
                    let strict_media_failed = strict_media
                        && (!missing_media.is_empty() || !unused_media_resources.is_empty());

                    // Keep `.test.pr` execution deterministic when `media.lock` resolved
                    // local blobs, while reusing `target_checked` for `--against`!
                    let for_tests = if media_steps.iter().any(|step| step.chosen.is_some()) {
                        primer_folder::compile_with_options(
                            &folder_input,
                            CompileOptions {
                                media: &[],
                                packages: external,
                                catalog,
                                budget,
                                host_features,
                                targets: &target_refs,
                                declared_capabilities: cap_refs,
                                library_package: None,
                                library_exports: None,
                            },
                        )
                    } else {
                        Compiled::Built(built)
                    };

                    match for_tests {
                        Compiled::Refused(refused) => (
                            CompileStage::Failed { refused },
                            TestBucket {
                                status: StageStatus::Blocked,
                                tests: Vec::new(),
                                passed: 0,
                                failed: 0,
                                filter_matched_none: false,
                            },
                            TestBucket {
                                status: StageStatus::Blocked,
                                tests: Vec::new(),
                                passed: 0,
                                failed: 0,
                                filter_matched_none: false,
                            },
                            ExploreStage {
                                status: StageStatus::Blocked,
                                report: None,
                                grouped: Vec::new(),
                            },
                            DiffStage::Blocked {
                                baseline: baseline_display.clone(),
                            },
                        ),
                        Compiled::Built(mut built_for_tests) => {
                            let mut warnings = built_for_tests.warnings.clone();
                            append_budget_warnings(&mut warnings, glb_budget_warnings);

                            let compile_status = if strict_media_failed {
                                StageStatus::Failed
                            } else {
                                StageStatus::Clean
                            };

                            // 3 & 4. Run stories and takes ONCE, strictly partitioned.
                            if let Some(pattern) = filter {
                                let needle = pattern.to_lowercase();
                                built_for_tests.tests.retain(|test| {
                                    test.name.contains(pattern)
                                        || test.name.to_lowercase().contains(&needle)
                                });
                            }
                            let all_tested = if built_for_tests.tests.is_empty() {
                                Vec::new()
                            } else if json {
                                primer_folder::test_with_properties_and_runner(
                                    &built_for_tests,
                                    &handed,
                                    &label(folder),
                                    runner,
                                )
                            } else {
                                primer_folder::test_with_runner(
                                    &built_for_tests,
                                    &handed,
                                    &label(folder),
                                    runner,
                                )
                            };
                            let filter_matched_none =
                                filter.is_some() && all_tested.is_empty();

                            let mut stories_vec = Vec::new();
                            let mut takes_vec = Vec::new();
                            for item in all_tested {
                                if item.kind == "take" {
                                    takes_vec.push(item);
                                } else {
                                    stories_vec.push(item);
                                }
                            }
                            let stories_failed = stories_vec
                                .iter()
                                .filter(|t| t.failure.is_some())
                                .count();
                            let stories_passed = stories_vec.len().saturating_sub(stories_failed);
                            let stories_status = if filter_matched_none || stories_failed > 0 {
                                StageStatus::Failed
                            } else {
                                StageStatus::Clean
                            };

                            let takes_failed = takes_vec
                                .iter()
                                .filter(|t| t.failure.is_some())
                                .count();
                            let takes_passed = takes_vec.len().saturating_sub(takes_failed);
                            let takes_status = if takes_vec.is_empty() {
                                StageStatus::Omitted
                            } else if takes_failed > 0 {
                                StageStatus::Failed
                            } else {
                                StageStatus::Clean
                            };

                            // 5. Bounded failure-path exploration.
                            let explore_stage = if filter_matched_none {
                                ExploreStage {
                                    status: StageStatus::Clean,
                                    report: Some(ExploreReport::default()),
                                    grouped: Vec::new(),
                                }
                            } else {
                                let repro_path = synthetic_repro_path(root_name);
                                let base_files: Vec<(&str, &str)> = handed
                                    .iter()
                                    .copied()
                                    .filter(|(path, _)| !path.ends_with(".test.pr"))
                                    .collect();
                                let report = explore_folder_with_replayer(
                                    &built_for_tests,
                                    &handed,
                                    None,
                                    full.explore,
                                    |repro_src| {
                                        let mut with_repro = base_files.clone();
                                        with_repro.push((repro_path.as_str(), repro_src));
                                        let repro_folder = Folder {
                                            root: root_name,
                                            header: HEADER,
                                            files: &with_repro,
                                            assets: &rows,
                                            drawings: &drawings,
                                        };
                                        match primer_folder::compile_with_options(
                                            &repro_folder,
                                            CompileOptions {
                                                media: &[],
                                                packages: external,
                                                catalog,
                                                budget,
                                                host_features,
                                                targets: &target_refs,
                                                declared_capabilities: cap_refs,
                                                library_package: None,
                                                library_exports: None,
                                            },
                                        ) {
                                            Compiled::Built(repro_built) => repro_built
                                                .tests
                                                .into_iter()
                                                .find(|t| t.file == repro_path),
                                            Compiled::Refused(_) => None,
                                        }
                                    },
                                );
                                let grouped = group_findings(&report.findings);
                                let has_failing =
                                    report.has_findings_at_or_above(full.min_severity);
                                let status = if full.fail_on_explore && has_failing {
                                    StageStatus::Failed
                                } else if report.any_truncated {
                                    StageStatus::Truncated
                                } else if has_failing {
                                    StageStatus::Failed
                                } else {
                                    StageStatus::Clean
                                };
                                ExploreStage {
                                    status,
                                    report: Some(report),
                                    grouped,
                                }
                            };

                            // 6. Optional `--against <baseline>` semantic diff (full baseline compile
                            //    including emission and GLB validation; target is already compiled).
                            let diff_stage = match (&full.against, target_checked.as_ref()) {
                                (Some(baseline_path), Some(target)) => compile_and_diff_baseline(
                                    baseline_path,
                                    root_override,
                                    cli_libs,
                                    platform,
                                    target,
                                ),
                                (Some(baseline_path), None) => DiffStage::Blocked {
                                    baseline: Some(lossy(baseline_path.as_os_str())),
                                },
                                (None, _) => DiffStage::Omitted,
                            };

                            (
                                CompileStage::Built {
                                    status: compile_status,
                                    warnings,
                                    media: media_summary,
                                    media_steps,
                                    missing_media,
                                    unused_media_resources,
                                    unused_components,
                                    server_read_advisories,
                                    svg_metrics,
                                },
                                TestBucket {
                                    status: stories_status,
                                    tests: stories_vec,
                                    passed: stories_passed,
                                    failed: stories_failed,
                                    filter_matched_none,
                                },
                                TestBucket {
                                    status: takes_status,
                                    tests: takes_vec,
                                    passed: takes_passed,
                                    failed: takes_failed,
                                    filter_matched_none: false,
                                },
                                explore_stage,
                                diff_stage,
                            )
                        }
                    }
                }
            },
        };

    let compile_failed = match &compile_stage {
        CompileStage::Failed { .. } => true,
        CompileStage::Built { status, .. } => *status == StageStatus::Failed,
    };
    let format_failed = format_stage.status == StageStatus::Failed;
    let stories_failed = stories_stage.status == StageStatus::Failed;
    let takes_failed = takes_stage.status == StageStatus::Failed;
    let explore_hard_failed = full.fail_on_explore
        && explore_stage
            .report
            .as_ref()
            .is_some_and(|r| r.has_findings_at_or_above(full.min_severity));
    let diff_cmd_failed = matches!(diff_stage, DiffStage::CommandFailed { .. });
    let diff_compile_failed = matches!(diff_stage, DiffStage::CompileFailed { .. });

    let exit_code = if diff_cmd_failed {
        WRONG
    } else if compile_failed
        || format_failed
        || stories_failed
        || takes_failed
        || explore_hard_failed
        || diff_compile_failed
    {
        REFUSED
    } else {
        CLEAN
    };
    let ok = exit_code == CLEAN;

    if json {
        let rendered = render_full_json(
            &input_digest,
            root_name,
            filter,
            strict_media,
            &full,
            ok,
            exit_code,
            &compile_stage,
            &format_stage,
            &stories_stage,
            &takes_stage,
            &explore_stage,
            &diff_stage,
        );
        let _ = writeln!(out, "{rendered}");
    } else {
        let rendered = render_full_text(
            &files,
            &libraries.module_texts(),
            &full,
            ok,
            exit_code,
            &compile_stage,
            &format_stage,
            &stories_stage,
            &takes_stage,
            &explore_stage,
            &diff_stage,
        );
        let _ = out.write_all(rendered.as_bytes());
    }
    exit_code
}

fn check_format_in_memory(files: &[(String, String)]) -> FormatStage {
    let mut files_scanned = 0usize;
    let mut changed = Vec::new();
    for (path, text) in files {
        if !path.ends_with(SOURCE) {
            continue;
        }
        files_scanned = files_scanned.saturating_add(1);
        if !primer_fmt::check_formatted(text) {
            changed.push(path.clone());
        }
    }
    let status = if changed.is_empty() {
        StageStatus::Clean
    } else {
        StageStatus::Failed
    };
    FormatStage {
        status,
        files_scanned,
        changed,
    }
}

fn collect_missing_media(
    strict_media: bool,
    media_steps: &[MediaStep],
    built: &primer_folder::Built,
    owned_media: &[OwnedResolvedMedia],
) -> Vec<MissingMedia> {
    if !strict_media {
        return Vec::new();
    }
    let mut missing: Vec<MissingMedia> = media_steps
        .iter()
        .filter(|step| step.chosen.is_none())
        .map(|step| MissingMedia {
            key: step.key.clone(),
            file: step.file.clone(),
            line: step.line,
            kind: media_kind_name(step.kind),
        })
        .collect();
    for drawn in built.drawn_files() {
        let Some(video_hash) = media_video_poster_hash(drawn) else {
            continue;
        };
        if owned_media
            .iter()
            .any(|media| media.poster.as_ref().is_some_and(|poster| poster.path == drawn))
        {
            continue;
        }
        let chosen_digest = format!("sha256:{video_hash}");
        let (key, file, line) = match media_steps
            .iter()
            .find(|step| step.chosen.as_deref() == Some(chosen_digest.as_str()))
        {
            Some(step) => (step.key.clone(), step.file.clone(), step.line),
            None => (drawn.to_owned(), MEDIA_LOCK_PATH.to_owned(), 1),
        };
        missing.push(MissingMedia {
            key,
            file,
            line,
            kind: "video poster",
        });
    }
    missing
}

/// Runs full compilation (checking, plan emission, shader/script/drawing
/// compilation, and `.glb` validation) on `--against <baseline>` so emission-
/// only refusals (`limit.per_run`, `limit.plan`, `limit.work`, invalid `.glb`)
/// are rejected just like target compilation before computing `SemanticDiff`.
fn compile_and_diff_baseline(
    baseline_path: &Path,
    root_override: Option<&str>,
    cli_libs: &[(String, PathBuf)],
    platform: Option<TargetPlatform>,
    target: &primer_compile::checked::Checked,
) -> DiffStage {
    let baseline = lossy(baseline_path.as_os_str());
    if let Err(said) = ensure_folder(baseline_path) {
        return DiffStage::CommandFailed {
            baseline,
            saids: vec![said],
        };
    }
    let config = match load_project_config(baseline_path) {
        Ok(cfg) => cfg,
        Err(said) => {
            return DiffStage::CommandFailed {
                baseline,
                saids: vec![said],
            };
        }
    };
    if config.as_ref().is_some_and(|c| c.kind == ProjectKind::Lib) {
        return DiffStage::CommandFailed {
            baseline,
            saids: vec![Said::about_line(
                &said::BAD_VALUE,
                "`nux check --against` runs on `[app]` folders, not `[lib]` packages".to_owned(),
            )],
        };
    }
    let catalog = match &config {
        Some(cfg) => match cfg.resolve_catalog(platform) {
            Ok(catalog) => catalog,
            Err(msg) => {
                return DiffStage::CommandFailed {
                    baseline,
                    saids: vec![Said::about_line(&said::BAD_VALUE, msg)],
                };
            }
        },
        None => match platform {
            Some(TargetPlatform::Standalone) => CatalogSpec::STANDALONE,
            Some(TargetPlatform::Nuxie) | None => CatalogSpec::HOSTED,
        },
    };
    let budget = config.as_ref().map_or(AdmissionBudget::Mobile, |c| c.budget);
    let allow_hatches = config.as_ref().is_some_and(|c| c.host_hatches);
    let libraries = match load_external_libraries(baseline_path, config.as_ref(), cli_libs) {
        Ok(libraries) => libraries,
        Err(saids) => return DiffStage::CommandFailed { baseline, saids },
    };
    let Loaded { files, assets } = match load_excluding(baseline_path, &libraries.excluded_dirs) {
        Ok(loaded) => loaded,
        Err(saids) => return DiffStage::CommandFailed { baseline, saids },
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

    let handed: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let rows: Vec<Asset<'_>> = assets
        .iter()
        .map(|(path, kind, bytes)| Asset {
            path: path.as_str(),
            kind: *kind,
            bytes: *bytes,
        })
        .collect();
    let owned_media = load_resolved_media(baseline_path, &assets);
    let resolved_media: Vec<ResolvedMedia<'_>> = owned_media
        .iter()
        .map(OwnedResolvedMedia::as_resolved)
        .collect();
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
    let folder_input = Folder {
        root: &root_name,
        header: HEADER,
        files: &handed,
        assets: &rows,
        drawings: &drawings,
    };

    let library_files = libraries.module_texts();
    let (compiled, checked) = primer_folder::compile_with_options_and_checked(
        &folder_input,
        CompileOptions {
            media: &resolved_media,
            packages: external,
            catalog,
            budget,
            host_features,
            targets: &target_refs,
            declared_capabilities: cap_refs_storage.as_deref(),
            library_package: None,
            library_exports: None,
        },
    );

    match compiled {
        Compiled::Refused(refused) => DiffStage::CompileFailed {
            baseline,
            refused,
            files,
            library_files,
        },
        Compiled::Built(built) => match inspect_and_validate_model3d_assets(baseline_path, Some(&libraries), &built, &assets) {
            Err(refused) => DiffStage::CompileFailed {
                baseline,
                refused,
                files,
                library_files,
            },
            Ok(_) => match checked {
                Some(base_checked) => {
                    let diff = diff_programs(&base_checked, target);
                    let status = if diff.is_empty() {
                        StageStatus::Clean
                    } else {
                        StageStatus::Changed
                    };
                    DiffStage::Evaluated {
                        status,
                        baseline,
                        diff,
                    }
                }
                None => DiffStage::CommandFailed {
                    baseline,
                    saids: vec![Said::about_line(
                        &said::BAD_VALUE,
                        "baseline compiled without a checked program".to_owned(),
                    )],
                },
            },
        },
    }
}

fn finding_group_key(finding: &ExploreFinding) -> String {
    let target = match &finding.kind {
        ExploreFindingKind::SilentTransportFailure {
            extern_name,
            target_kind,
            target_name,
            ..
        }
        | ExploreFindingKind::LateReplyDuplicateNavigation {
            extern_name,
            target_kind,
            target_name,
            ..
        }
        | ExploreFindingKind::LateReplyRouteHijack {
            extern_name,
            target_kind,
            target_name,
            ..
        }
        | ExploreFindingKind::LateReplyStaleWrite {
            extern_name,
            target_kind,
            target_name,
            ..
        } => format!("{extern_name}:{target_kind}:{target_name}"),
        ExploreFindingKind::DuplicateCallWhilePending {
            extern_name,
            control_id,
        } => format!("{extern_name}:{control_id}"),
        ExploreFindingKind::StuckAfterFailure {
            extern_name,
            control_id,
            ..
        } => format!("{extern_name}:{control_id}"),
        ExploreFindingKind::FaultOnOutcome {
            extern_name,
            fault_code,
            ..
        } => format!("{extern_name}:{fault_code}"),
    };
    format!(
        "{}|{}|{}",
        finding.category.as_str(),
        finding.kind.tag(),
        target
    )
}

fn group_findings(findings: &[ExploreFinding]) -> Vec<GroupedFinding> {
    let mut map: BTreeMap<String, (&'static str, &'static str, &'static str, Vec<usize>)> =
        BTreeMap::new();
    for (idx, finding) in findings.iter().enumerate() {
        let key = finding_group_key(finding);
        map.entry(key)
            .or_insert_with(|| {
                (
                    finding.category.as_str(),
                    finding.severity.as_str(),
                    finding.kind.tag(),
                    Vec::new(),
                )
            })
            .3
            .push(idx);
    }
    map.into_iter()
        .map(|(group_key, (category, severity, kind, finding_indices))| GroupedFinding {
            group_key,
            category,
            severity,
            kind,
            finding_indices,
        })
        .collect()
}

fn json_opt_str(val: Option<&str>) -> String {
    match val {
        Some(s) => json_string(s),
        None => "null".to_owned(),
    }
}

fn strip_json_braces(obj: &str) -> &str {
    obj.strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .unwrap_or(obj)
}

#[allow(clippy::too_many_arguments)]
fn render_full_json(
    input_digest: &str,
    root_name: &str,
    filter: Option<&str>,
    strict_media: bool,
    full: &FullOptions,
    ok: bool,
    exit_code: i32,
    compile: &CompileStage,
    format: &FormatStage,
    stories: &TestBucket,
    takes: &TestBucket,
    explore: &ExploreStage,
    diff: &DiffStage,
) -> String {
    let strictness = if full.fail_on_explore {
        "fail-on-explore"
    } else {
        "default"
    };
    let against_display = full.against.as_ref().map(|p| lossy(p.as_os_str()));

    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"report_version\":{},\"compiler_version\":{},\"plan_format_version\":{},\"input_digest\":{},\"options\":{{\"root\":{},\"filter\":{},\"strict_media\":{},\"against\":{},\"min_severity\":{},\"only_mutations\":{},\"max_branches\":{},\"max_depth\":{},\"fail_on_explore\":{}}},\"strictness\":{},\"ok\":{},\"exit_code\":{},\"stages\":{{",
        REPORT_VERSION,
        json_string(env!("CARGO_PKG_VERSION")),
        PLAN_FORMAT_VERSION,
        json_string(input_digest),
        json_string(root_name),
        json_opt_str(filter),
        strict_media,
        json_opt_str(against_display.as_deref()),
        json_string(full.min_severity.as_str()),
        full.explore.only_mutations,
        full.explore.max_branches,
        full.explore.max_depth,
        full.fail_on_explore,
        json_string(strictness),
        ok,
        exit_code,
    );

    // stages.compile
    out.push_str("\"compile\":");
    write_compile_stage_json(&mut out, compile);

    // stages.format
    out.push_str(",\"format\":");
    write_format_stage_json(&mut out, format);

    // stages.stories
    out.push_str(",\"stories\":");
    write_test_bucket_json(&mut out, stories);

    // stages.takes
    out.push_str(",\"takes\":");
    write_test_bucket_json(&mut out, takes);

    // stages.explore
    out.push_str(",\"explore\":");
    write_explore_stage_json(&mut out, explore, full);

    // stages.diff
    out.push_str(",\"diff\":");
    write_diff_stage_json(&mut out, diff);

    // advisories (strictly separated from behavioral failures: Wave D `independent_server_reads`,
    // Wave C1a `explore_info` & `coverage_gaps`).
    let server_reads_json = match compile {
        CompileStage::Built {
            server_read_advisories,
            ..
        } => server_read_groups_json(server_read_advisories),
        CompileStage::Failed { .. } => "[]".to_owned(),
    };
    let _ = write!(
        out,
        "}},\"advisories\":{{\"independent_server_reads\":{server_reads_json},\"explore_info\":["
    );
    if let Some(report) = &explore.report {
        let mut first = true;
        for finding in &report.findings {
            if finding.severity != ExploreSeverity::Info {
                continue;
            }
            if !first {
                out.push(',');
            }
            first = false;
            let _ = write!(
                out,
                "{{\"category\":{},\"kind\":{},\"test\":{},\"file\":{},\"line\":{},\"summary\":{}}}",
                json_string(finding.category.as_str()),
                json_string(finding.kind.tag()),
                json_string(&finding.test),
                json_string(&finding.file),
                finding.line,
                json_string(&finding.summary),
            );
        }
    }
    out.push_str("],\"coverage_gaps\":[");
    if let Some(report) = &explore.report {
        for (i, gap) in report.coverage_gaps.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            write_coverage_gap_json(&mut out, gap);
        }
    }
    out.push_str("]}}");
    out
}

fn write_coverage_gap_json(out: &mut String, gap: &ExploreCoverageGap) {
    let due = gap
        .due_ms
        .map_or_else(|| "null".to_owned(), |ms| ms.to_string());
    let _ = write!(
        out,
        "{{\"test\":{},\"file\":{},\"line\":{},\"task\":{},\"kind\":{},\"due_ms\":{},\"reason\":{}}}",
        json_string(&gap.test),
        json_string(&gap.file),
        gap.line,
        json_string(&gap.task),
        json_string(&gap.kind),
        due,
        json_string(&gap.reason),
    );
}

fn write_compile_stage_json(out: &mut String, stage: &CompileStage) {
    match stage {
        CompileStage::Failed { refused } => {
            let refused_json = refused.json();
            let inner = strip_json_braces(&refused_json);
            let _ = write!(
                out,
                "{{\"status\":{},{inner},\"warnings\":[],\"warnings_more\":0,\"media\":[],\"media_steps\":[],\"missing_media\":[],\"unused_media_resources\":[],\"unused_components\":[],\"svg_metrics\":{{\"live_count\":0,\"live_bytes\":0,\"dead_count\":0,\"dead_bytes\":0}}}}",
                json_string(StageStatus::Failed.as_str()),
            );
        }
        CompileStage::Built {
            status,
            warnings,
            media,
            media_steps,
            missing_media,
            unused_media_resources,
            unused_components,
            server_read_advisories: _,
            svg_metrics,
        } => {
            let _ = write!(
                out,
                "{{\"status\":{},\"stage\":\"written\",\"ran_out\":false,\"more\":0,\"refusals\":[],\"faults\":[],{}:{},\"warnings_more\":{},\"media\":[",
                json_string(status.as_str()),
                json_string(warnings::FIELD),
                warnings.json(),
                warnings.more,
            );
            for (i, row) in media.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let _ = write!(
                    out,
                    "{{\"owner\":{},\"subject\":{},\"when\":{},\"pictures\":{}}}",
                    json_string(&row.owner),
                    json_string(&row.subject),
                    json_string(row.when.word()),
                    row.pictures,
                );
            }
            out.push_str("],\"media_steps\":[");
            for (i, step) in media_steps.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_media_step_json(out, step);
            }
            out.push_str("],\"missing_media\":[");
            for (i, item) in missing_media.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let _ = write!(
                    out,
                    "{{\"key\":{},\"file\":{},\"line\":{},\"kind\":{}}}",
                    json_string(&item.key),
                    json_string(&item.file),
                    item.line,
                    json_string(item.kind),
                );
            }
            out.push_str("],\"unused_media_resources\":[");
            for (i, item) in unused_media_resources.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let _ = write!(
                    out,
                    "{{\"key\":{},\"resource\":{},\"step\":{},\"kind\":{},\"file\":{},\"line\":{}}}",
                    json_string(&item.key),
                    json_string(&item.resource),
                    json_opt_str(item.step.as_deref()),
                    json_string(media_kind_name(item.kind)),
                    json_string(&item.file),
                    item.line,
                );
            }
            out.push_str("],\"unused_components\":[");
            for (i, item) in unused_components.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let _ = write!(
                    out,
                    "{{\"name\":{},\"file\":{},\"line\":{},\"svg_count\":{},\"svg_bytes\":{}}}",
                    json_string(&item.name),
                    json_string(&item.file),
                    item.line,
                    item.svg_count,
                    item.svg_bytes,
                );
            }
            let _ = write!(
                out,
                "],\"svg_metrics\":{{\"live_count\":{},\"live_bytes\":{},\"dead_count\":{},\"dead_bytes\":{}}}}}",
                svg_metrics.live_count,
                svg_metrics.live_bytes,
                svg_metrics.dead_count,
                svg_metrics.dead_bytes,
            );
        }
    }
}

fn write_format_stage_json(out: &mut String, stage: &FormatStage) {
    let _ = write!(
        out,
        "{{\"status\":{},\"files_scanned\":{},\"files_changed\":{},\"changed\":[",
        json_string(stage.status.as_str()),
        stage.files_scanned,
        stage.changed.len(),
    );
    for (i, path) in stage.changed.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&json_string(path));
    }
    out.push_str("]}");
}

fn write_test_bucket_json(out: &mut String, bucket: &TestBucket) {
    let _ = write!(
        out,
        "{{\"status\":{},\"total\":{},\"passed\":{},\"failed\":{}",
        json_string(bucket.status.as_str()),
        bucket.tests.len(),
        bucket.passed,
        bucket.failed,
    );
    if bucket.filter_matched_none {
        out.push_str(",\"filter_matched_none\":true");
    }
    out.push_str(",\"tests\":[");
    for (i, item) in bucket.tests.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&test_result_json(item));
    }
    out.push_str("]}");
}

fn write_explore_stage_json(out: &mut String, stage: &ExploreStage, full: &FullOptions) {
    let _ = write!(
        out,
        "{{\"status\":{},\"budgets\":{{\"max_branches\":{},\"max_depth\":{},\"max_enum_outcomes\":{},\"only_mutations\":{},\"min_severity\":{}}}",
        json_string(stage.status.as_str()),
        full.explore.max_branches,
        full.explore.max_depth,
        full.explore.max_enum_outcomes,
        full.explore.only_mutations,
        json_string(full.min_severity.as_str()),
    );
    match &stage.report {
        Some(report) => {
            let obj = report.json_object();
            let inner = strip_json_braces(&obj);
            let _ = write!(
                out,
                ",\"branches_explored\":{},\"skipped_calls\":{},\"grouped_findings\":[",
                report.total_explored_branches, report.total_skipped_non_oldest,
            );
            for (i, group) in stage.grouped.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let indices: Vec<String> = group
                    .finding_indices
                    .iter()
                    .map(usize::to_string)
                    .collect();
                let _ = write!(
                    out,
                    "{{\"group_key\":{},\"category\":{},\"severity\":{},\"kind\":{},\"count\":{},\"finding_indices\":[{}]}}",
                    json_string(&group.group_key),
                    json_string(group.category),
                    json_string(group.severity),
                    json_string(group.kind),
                    group.finding_indices.len(),
                    indices.join(","),
                );
            }
            let _ = write!(out, "],{inner}}}");
        }
        None => {
            out.push_str(
                ",\"branches_explored\":0,\"explored_branches\":0,\"skipped_calls\":0,\"skipped_non_oldest\":0,\"logical_calls\":0,\"attempt_count\":0,\"truncated\":false,\"counts\":{\"error\":0,\"warning\":0,\"info\":0},\"coverage_gaps\":[],\"groups\":[],\"grouped_findings\":[],\"stories\":[],\"findings\":[]}",
            );
        }
    }
}

fn write_diff_stage_json(out: &mut String, stage: &DiffStage) {
    match stage {
        DiffStage::Omitted => {
            out.push_str(
                "{\"status\":\"omitted\",\"baseline\":null,\"semantic_diff\":null,\"error\":null}",
            );
        }
        DiffStage::Blocked { baseline } => {
            let _ = write!(
                out,
                "{{\"status\":\"blocked\",\"baseline\":{},\"semantic_diff\":null,\"error\":null}}",
                json_opt_str(baseline.as_deref()),
            );
        }
        DiffStage::Evaluated {
            status,
            baseline,
            diff,
        } => {
            let _ = write!(
                out,
                "{{\"status\":{},\"baseline\":{},\"semantic_diff\":{},\"error\":null}}",
                json_string(status.as_str()),
                json_string(baseline),
                diff.json(),
            );
        }
        DiffStage::CommandFailed { baseline, saids } => {
            let summary: Vec<&str> = saids.iter().map(Said::message).collect();
            let _ = write!(
                out,
                "{{\"status\":\"failed\",\"baseline\":{},\"semantic_diff\":null,\"error\":{{\"kind\":\"command\",\"message\":{},\"refusals\":[",
                json_string(baseline),
                json_string(&summary.join("; ")),
            );
            for (i, said) in saids.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let _ = write!(
                    out,
                    "{{\"id\":{},\"file\":{},\"message\":{}}}",
                    json_string(said.mistake_id()),
                    json_string(said.path()),
                    json_string(said.message()),
                );
            }
            out.push_str("]}}");
        }
        DiffStage::CompileFailed {
            baseline,
            refused,
            ..
        } => {
            let _ = write!(
                out,
                "{{\"status\":\"failed\",\"baseline\":{},\"semantic_diff\":null,\"error\":{{\"kind\":\"compile_refused\",\"refused\":{}}}}}",
                json_string(baseline),
                refused.json(),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_full_text(
    files: &[(String, String)],
    library_files: &[(String, String)],
    full: &FullOptions,
    ok: bool,
    exit_code: i32,
    compile: &CompileStage,
    format: &FormatStage,
    stories: &TestBucket,
    takes: &TestBucket,
    explore: &ExploreStage,
    diff: &DiffStage,
) -> String {
    let mut out = String::new();
    let handed: Vec<(&str, &str)> = files
        .iter()
        .chain(library_files.iter())
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();

    // 1. Compile
    match compile {
        CompileStage::Failed { refused } => {
            let _ = writeln!(out, "[compile: failed]");
            out.push_str(&refused.text(&handed));
        }
        CompileStage::Built {
            status,
            warnings,
            missing_media,
            unused_media_resources,
            ..
        } => {
            let _ = writeln!(out, "[compile: {}]", status.as_str());
            if !warnings.warnings.is_empty() {
                out.push_str(&warnings.text(&handed));
            }
            for item in missing_media {
                let _ = writeln!(
                    out,
                    "missing media: `{}` ({}:{}) has no resolved {} in `.nuxie/media/`.",
                    item.key, item.file, item.line, item.kind
                );
            }
            for item in unused_media_resources {
                let _ = writeln!(
                    out,
                    "unused media: `{}` ({}:{}) is declared in `nuxie/media` ({}) but never referenced.",
                    item.key,
                    item.file,
                    item.line,
                    media_kind_name(item.kind),
                );
            }
        }
    }

    // 2. Format
    let _ = writeln!(
        out,
        "[format: {}] {} of {} .pr file(s) need formatting",
        format.status.as_str(),
        format.changed.len(),
        format.files_scanned,
    );
    for path in &format.changed {
        let _ = writeln!(out, "  would format {path}");
    }

    // 3. Stories
    let _ = writeln!(
        out,
        "[stories: {}] {}/{} passed",
        stories.status.as_str(),
        stories.passed,
        stories.tests.len(),
    );
    for test in &stories.tests {
        if let Some(failure) = &test.failure {
            let _ = write!(out, "{failure}\n\n");
        }
    }

    // 4. Takes
    let _ = writeln!(
        out,
        "[takes: {}] {}/{} passed",
        takes.status.as_str(),
        takes.passed,
        takes.tests.len(),
    );
    for test in &takes.tests {
        if let Some(failure) = &test.failure {
            let _ = write!(out, "{failure}\n\n");
        }
    }

    // 5. Explore
    let _ = writeln!(out, "[explore: {}]", explore.status.as_str());
    if let Some(report) = &explore.report {
        out.push_str(&report.text_with_min_severity(full.min_severity));
    }

    // 6. Diff
    match diff {
        DiffStage::Omitted => {
            let _ = writeln!(out, "[diff: omitted]");
        }
        DiffStage::Blocked { .. } => {
            let _ = writeln!(out, "[diff: blocked]");
        }
        DiffStage::Evaluated {
            status,
            baseline,
            diff,
        } => {
            let _ = writeln!(out, "[diff: {}] against {baseline}", status.as_str());
            out.push_str(&diff.text());
        }
        DiffStage::CommandFailed { baseline, saids } => {
            let _ = writeln!(out, "[diff: failed] against {baseline}");
            for said in saids {
                let _ = writeln!(out, "  {}", said.message());
            }
        }
        DiffStage::CompileFailed {
            baseline,
            refused,
            files: base_files,
            library_files: base_libs,
        } => {
            let _ = writeln!(out, "[diff: failed] baseline `{baseline}` failed compilation");
            let base_handed: Vec<(&str, &str)> = base_files
                .iter()
                .chain(base_libs.iter())
                .map(|(p, t)| (p.as_str(), t.as_str()))
                .collect();
            out.push_str(&refused.text(&base_handed));
        }
    }

    // 7. Non-blocking advisories (Wave D independent server reads).
    if let CompileStage::Built {
        server_read_advisories,
        ..
    } = compile
        && !server_read_advisories.is_empty()
    {
        out.push_str(&format_server_read_advisories_text(server_read_advisories));
    }

    let _ = writeln!(
        out,
        "full check {}: exit {exit_code}",
        if ok { "passed" } else { "failed" }
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_format_check_detects_unformatted_without_disk_io() {
        let formatted = "component App\n  view\n    text \"hi\"\n";
        let unformatted = "component App\n  state x   =   1\n  view\n    text \"hi\"\n";
        let files = vec![
            ("a.pr".to_owned(), formatted.to_owned()),
            ("b.pr".to_owned(), unformatted.to_owned()),
            ("shader.wgsl".to_owned(), "fn main() {}".to_owned()),
        ];
        let stage = check_format_in_memory(&files);
        assert_eq!(stage.files_scanned, 2);
        assert_eq!(stage.changed, vec!["b.pr".to_owned()]);
        assert_eq!(stage.status, StageStatus::Failed);
    }
}
