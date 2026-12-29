//! `nux migrate`: runs named versioned static Primer codemods over one or more
//! `.pr` files, directories, and (with `--markdown`) fenced ```` ```primer ````
//! documentation blocks.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use primer_codemod::{
    FileChange, MarkdownOptions, MigrateOptions, MigrateReport, UnwrapSomeError,
    extract_primer_blocks, find_codemod, list_codemods, run_codemod, unwrap_some_folder,
};
use primer_compile::{Asset, CheckOptions, ResolvedMedia, json_string, read as parse_primer};
use primer_folder::{AdmissionBudget, CatalogSpec, HostFeatures, ROOT};

use crate::check::{
    LIB_FLAG, OwnedResolvedMedia, PLATFORM_FLAG, ROOT_FLAG, STANDALONE_FLAG, is_flag,
    load_excluding_dirs, load_external_libraries, load_resolved_media, parse_lib_arg,
    parse_platform_arg, resolve_cli_platform, twice,
};
use crate::manifest_config::{ProjectKind, TargetPlatform, load_project_config};
use crate::said::{self, Said};
use crate::{CLEAN, JSON, REFUSED, asks_help, json_asked, lossy, usage};

pub(crate) const USAGE: &str = "  nux migrate --list [--json]
  nux migrate <codemod> <path>... [--write] [--diff] [--verify] [--markdown]
              [--include-refused] [--root <name>] [--lib <pkg>=<dir>]...
              [--standalone | --platform <standalone|nuxie>] [--json]
      Runs a named static Primer codemod across one or more .pr files or
      directories (recursively skipping symlinks, .git, target, and
      node_modules). Pass --markdown to also upgrade ```primer code fences in
      .md files (skipping `refused=` negative examples unless
      --include-refused is given). Compiler-checked folder codemods such as
      `unwrap-some-v1` load `nux.toml` dependencies (and optional `--root`,
      `--lib`, `--standalone` / `--platform`), and `--verify` / `--write`
      confirms post-migration compilation, idempotence, and zero semantic diff.
      Runs as a dry-run by default; pass --write to save changes and --verify
      to check idempotency and validity.
      Exits 0 on clean migration, 1 if manual reviews or --verify checks fail,
      and 2 when the command itself is wrong.
";

const LIST_FLAG: &str = "--list";
const WRITE_FLAG: &str = "--write";
const DIFF_FLAG: &str = "--diff";
const VERIFY_FLAG: &str = "--verify";
const MARKDOWN_FLAG: &str = "--markdown";
const INCLUDE_REFUSED_FLAG: &str = "--include-refused";

/// Directory names skipped during recursive `nux migrate` discovery.
const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules", "dist", ".next", ".turbo"];

enum Mode {
    List { json: bool },
    Run(RunArgs),
}

struct RunArgs {
    codemod_id: String,
    paths: Vec<PathBuf>,
    write: bool,
    diff: bool,
    verify: bool,
    markdown: bool,
    include_refused: bool,
    root: Option<String>,
    libs: Vec<(String, PathBuf)>,
    platform: Option<TargetPlatform>,
    json: bool,
}

pub(crate) fn run(args: &[OsString], out: &mut dyn Write) -> i32 {
    if asks_help(args) {
        usage(out);
        return CLEAN;
    }
    let mode = match parse_args(args) {
        Ok(mode) => mode,
        Err(said) => return said::say(out, json_asked(args), &[said]),
    };

    match mode {
        Mode::List { json } => {
            render_list(out, json);
            CLEAN
        }
        Mode::Run(asked) => run_migration(asked, out),
    }
}

fn run_migration(asked: RunArgs, out: &mut dyn Write) -> i32 {
    let Some(codemod) = find_codemod(&asked.codemod_id) else {
        let available: Vec<&str> = list_codemods().iter().map(|m| m.id()).collect();
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                format!(
                    "unknown codemod `{}` (available: {})",
                    asked.codemod_id,
                    available.join(", ")
                ),
            )],
        );
    };

    if codemod.id() == "unwrap-some-v1" {
        return run_unwrap_some_migration(asked, out);
    }

    if asked.root.is_some() || !asked.libs.is_empty() || asked.platform.is_some() {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                format!(
                    "`--root`, `--lib`, `--standalone`, and `--platform` are only used by compiler-checked folder codemods (`unwrap-some-v1`), not `{}`",
                    codemod.id()
                ),
            )],
        );
    }

    let discovered = match collect_targets(&asked.paths, asked.markdown) {
        Ok(files) => files,
        Err(saids) => return said::say(out, asked.json, &saids),
    };

    let input_pairs: Vec<(String, String)> = discovered
        .iter()
        .map(|entry| (entry.display_path.clone(), entry.source.clone()))
        .collect();

    let options = MigrateOptions {
        verify_idempotent: asked.verify,
        markdown: asked.markdown,
        markdown_options: MarkdownOptions { include_refused: asked.include_refused },
        format: false,
    };

    let report = match run_codemod(codemod, &input_pairs, options) {
        Ok(report) => report,
        Err(err) => {
            if asked.json {
                let _ = writeln!(
                    out,
                    "{{\"codemod\":{},\"error\":{}}}",
                    json_string(codemod.id()),
                    json_string(&err.to_string())
                );
            } else {
                let _ = writeln!(out, "Migration failed: {err}");
            }
            return REFUSED;
        }
    };

    let mut verify_failures: Vec<String> = Vec::new();
    if asked.verify {
        for change in &report.files {
            if change.path.ends_with(".pr") {
                check_no_new_parser_refusals(
                    &change.path,
                    &change.before,
                    &change.after,
                    &mut verify_failures,
                );
            } else if asked.markdown && change.path.ends_with(".md") {
                let before_blocks =
                    extract_primer_blocks(&change.before, options.markdown_options);
                let after_blocks = extract_primer_blocks(&change.after, options.markdown_options);
                if before_blocks.len() != after_blocks.len() {
                    verify_failures.push(format!(
                        "{}: codemod changed eligible Markdown ```primer block count from {} to {}",
                        change.path,
                        before_blocks.len(),
                        after_blocks.len()
                    ));
                } else {
                    for (idx, (before_block, after_block)) in
                        before_blocks.iter().zip(after_blocks.iter()).enumerate()
                    {
                        if before_block.source != after_block.source {
                            let label = format!(
                                "{}#primer-block-{}",
                                change.path,
                                idx.saturating_add(1)
                            );
                            check_no_new_parser_refusals(
                                &label,
                                &before_block.source,
                                &after_block.source,
                                &mut verify_failures,
                            );
                        }
                    }
                }
            }
        }
    }

    let can_write = verify_failures.is_empty();
    let wrote = asked.write && can_write;
    if wrote {
        for change in &report.files {
            if let Some(entry) = discovered.get(change.index)
                && let Err(said) = write_disk_file(&entry.disk_path, &change.path, &change.after)
            {
                return said::say(out, asked.json, &[said]);
            }
        }
    }

    if asked.json {
        if verify_failures.is_empty() {
            let _ = writeln!(out, "{}", report.to_json(wrote));
        } else {
            let base = report.to_json(wrote);
            let trimmed = base.strip_suffix('}').unwrap_or(&base);
            let mut full = String::from(trimmed);
            full.push_str(",\"verify_failures\":[");
            for (i, msg) in verify_failures.iter().enumerate() {
                if i > 0 {
                    full.push(',');
                }
                full.push_str(&json_string(msg));
            }
            full.push_str("]}");
            let _ = writeln!(out, "{full}");
        }
    } else {
        let text = render_text(&report, &verify_failures, wrote, asked.diff);
        let _ = out.write_all(text.as_bytes());
    }

    if verify_failures.is_empty() && report.reviews.is_empty() {
        CLEAN
    } else {
        REFUSED
    }
}

fn parse_args(args: &[OsString]) -> Result<Mode, Said> {
    let mut list = false;
    let mut write = false;
    let mut diff = false;
    let mut verify = false;
    let mut markdown = false;
    let mut include_refused = false;
    let mut root: Option<String> = None;
    let mut libs: Vec<(String, PathBuf)> = Vec::new();
    let mut standalone_flag = false;
    let mut platform_flag: Option<TargetPlatform> = None;
    let mut json = false;
    let mut positionals: Vec<OsString> = Vec::new();

    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == LIST_FLAG {
            if list {
                return Err(twice(LIST_FLAG));
            }
            list = true;
        } else if arg == WRITE_FLAG {
            if write {
                return Err(twice(WRITE_FLAG));
            }
            write = true;
        } else if arg == DIFF_FLAG {
            if diff {
                return Err(twice(DIFF_FLAG));
            }
            diff = true;
        } else if arg == VERIFY_FLAG {
            if verify {
                return Err(twice(VERIFY_FLAG));
            }
            verify = true;
        } else if arg == MARKDOWN_FLAG {
            if markdown {
                return Err(twice(MARKDOWN_FLAG));
            }
            markdown = true;
        } else if arg == INCLUDE_REFUSED_FLAG {
            if include_refused {
                return Err(twice(INCLUDE_REFUSED_FLAG));
            }
            include_refused = true;
        } else if arg == STANDALONE_FLAG {
            if standalone_flag {
                return Err(twice(STANDALONE_FLAG));
            }
            standalone_flag = true;
        } else if arg == PLATFORM_FLAG {
            if platform_flag.is_some() {
                return Err(twice(PLATFORM_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => platform_flag = Some(parse_platform_arg(&lossy(value))?),
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{PLATFORM_FLAG}` has no platform (`standalone` or `nuxie`) after it"),
                    ));
                }
            }
        } else if arg == ROOT_FLAG {
            if root.is_some() {
                return Err(twice(ROOT_FLAG));
            }
            match rest.next().filter(|name| !is_flag(name)) {
                Some(name) => root = Some(lossy(name)),
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{ROOT_FLAG}` has no name after it"),
                    ));
                }
            }
        } else if arg == LIB_FLAG {
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let (prefix, dir) = parse_lib_arg(&lossy(value))?;
                    if libs.iter().any(|(existing, _)| existing == &prefix) {
                        return Err(Said::about_line(
                            &said::FLAG_TWICE,
                            format!("`{LIB_FLAG}` is given twice for library `{prefix}`"),
                        ));
                    }
                    libs.push((prefix, dir));
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{LIB_FLAG}` has no `<pkg>=<dir>` after it"),
                    ));
                }
            }
        } else if arg == JSON {
            if json {
                return Err(twice(JSON));
            }
            json = true;
        } else if is_flag(arg) {
            return Err(Said::about_line(
                &said::UNKNOWN_FLAG,
                format!("`{}` is not a flag of `nux migrate`", lossy(arg)),
            ));
        } else {
            positionals.push(arg.clone());
        }
    }

    let platform = resolve_cli_platform(standalone_flag, platform_flag)?;

    if list {
        if !positionals.is_empty()
            || write
            || diff
            || verify
            || markdown
            || include_refused
            || root.is_some()
            || !libs.is_empty()
            || platform.is_some()
        {
            return Err(Said::about_line(
                &said::EXTRA_ARGUMENT,
                "`nux migrate --list` takes only `--json`".to_owned(),
            ));
        }
        return Ok(Mode::List { json });
    }

    let Some((first, rest_pos)) = positionals.split_first() else {
        return Err(Said::about_line(
            &said::BAD_VALUE,
            "missing codemod id (pass `--list` to see available codemods)".to_owned(),
        ));
    };
    if rest_pos.is_empty() {
        return Err(Said::about_line(
            &said::NO_FOLDER,
            "name at least one `.pr` file or directory to migrate".to_owned(),
        ));
    }

    Ok(Mode::Run(RunArgs {
        codemod_id: lossy(first),
        paths: rest_pos.iter().map(PathBuf::from).collect(),
        write,
        diff,
        verify,
        markdown,
        include_refused,
        root,
        libs,
        platform,
        json,
    }))
}

fn run_unwrap_some_migration(asked: RunArgs, out: &mut dyn Write) -> i32 {
    if asked.markdown || asked.include_refused {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                "`unwrap-some-v1` is a compiler-checked folder codemod and does not support `--markdown` or `--include-refused`".to_owned(),
            )],
        );
    }

    let mut total_scanned = 0usize;
    let mut combined_changes: Vec<FileChange> = Vec::new();
    let mut disk_targets: Vec<(PathBuf, String, String)> = Vec::new();
    let verify = asked.verify || asked.write;
    let multi_folder = asked.paths.len() > 1;

    for target in &asked.paths {
        let shown = lossy(target.as_os_str());
        let meta = match fs::symlink_metadata(target) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return said::say(
                    out,
                    asked.json,
                    &[Said::about(
                        &said::NOT_FOUND,
                        shown.clone(),
                        format!("nothing is at `{shown}`"),
                    )],
                );
            }
            Err(error) => {
                return said::say(
                    out,
                    asked.json,
                    &[Said::about(
                        &said::UNREADABLE,
                        shown.clone(),
                        format!("`{shown}` cannot be read: {error}"),
                    )],
                );
            }
        };
        if meta.file_type().is_symlink() {
            return said::say(
                out,
                asked.json,
                &[Said::about(
                    &said::UNREADABLE,
                    shown.clone(),
                    format!("refusing to migrate symbolic link `{shown}`"),
                )],
            );
        }

        if meta.file_type().is_file() {
            if !is_eligible_file(target, false) {
                return said::say(
                    out,
                    asked.json,
                    &[Said::about(
                        &said::NO_FILES,
                        shown.clone(),
                        format!("`{shown}` is not a `.pr` file"),
                    )],
                );
            }
            let source = match read_utf8(target, &shown) {
                Ok(s) => s,
                Err(s) => return said::say(out, asked.json, &[s]),
            };
            let display = normalize_display(target);
            let root_name = asked
                .root
                .clone()
                .unwrap_or_else(|| display.strip_suffix(".pr").unwrap_or(&display).to_owned());
            let files = vec![(display.clone(), source)];
            let catalog = match asked.platform {
                Some(TargetPlatform::Standalone) => CatalogSpec::STANDALONE,
                Some(TargetPlatform::Nuxie) | None => CatalogSpec::HOSTED,
            };
            let base_dir = target.parent().unwrap_or_else(|| Path::new("."));
            let libraries = match load_external_libraries(base_dir, None, &asked.libs) {
                Ok(libraries) => libraries,
                Err(saids) => return said::say(out, asked.json, &saids),
            };
            let pkg_buffers = libraries.graph.buffers();
            let borrowed_pkgs = pkg_buffers.build(&libraries.graph);
            let external = borrowed_pkgs.as_external_packages();
            let drawings = crate::symbols::symbol_drawings();
            let report = match unwrap_some_folder(
                &files,
                &root_name,
                CheckOptions {
                    drawings: &drawings,
                    external,
                    catalog,
                    verify_edits: false,
                    collect_redundant_some: true,
                    ..CheckOptions::default()
                },
                verify,
                false,
            ) {
                Ok(report) => report,
                Err(err) => {
                    let lib_files = libraries.module_texts();
                    return report_unwrap_some_error(out, asked.json, err, &files, &lib_files);
                }
            };
            total_scanned = total_scanned.saturating_add(report.files_scanned);
            for mut change in report.files {
                let idx = disk_targets.len();
                disk_targets.push((target.clone(), change.path.clone(), change.after.clone()));
                change.index = idx;
                combined_changes.push(change);
            }
            continue;
        }

        if !meta.file_type().is_dir() {
            return said::say(
                out,
                asked.json,
                &[Said::about(
                    &said::NOT_FOLDER,
                    shown.clone(),
                    format!("`{shown}` is neither a `.pr` file nor a Primer folder"),
                )],
            );
        }

        let config = match load_project_config(target) {
            Ok(cfg) => cfg,
            Err(s) => return said::say(out, asked.json, &[s]),
        };
        if config.as_ref().is_some_and(|c| c.kind == ProjectKind::Lib) {
            return said::say(
                out,
                asked.json,
                &[Said::about_line(
                    &said::BAD_VALUE,
                    format!(
                        "`{shown}` is a `[lib]` package; run `nux migrate unwrap-some-v1` on an `[app]` folder"
                    ),
                )],
            );
        }
        let catalog = match &config {
            Some(cfg) => match cfg.resolve_catalog(asked.platform) {
                Ok(catalog) => catalog,
                Err(msg) => {
                    return said::say(
                        out,
                        asked.json,
                        &[Said::about_line(&said::BAD_VALUE, msg)],
                    );
                }
            },
            None => match asked.platform {
                Some(TargetPlatform::Standalone) => CatalogSpec::STANDALONE,
                Some(TargetPlatform::Nuxie) | None => CatalogSpec::HOSTED,
            },
        };
        let budget = config.as_ref().map_or(AdmissionBudget::Mobile, |c| c.budget);
        let allow_hatches = config.as_ref().is_some_and(|c| c.host_hatches);
        let libraries = match load_external_libraries(target, config.as_ref(), &asked.libs) {
            Ok(libraries) => libraries,
            Err(saids) => return said::say(out, asked.json, &saids),
        };
        let loaded = match load_excluding_dirs(target, &libraries.excluded_dirs, SKIP_DIRS, true) {
            Ok(loaded) => loaded,
            Err(saids) => return said::say(out, asked.json, &saids),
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
        let root_name = asked
            .root
            .clone()
            .or_else(|| config.and_then(|c| c.root))
            .unwrap_or_else(|| ROOT.to_owned());

        let rows: Vec<Asset<'_>> = loaded
            .assets
            .iter()
            .map(|(path, kind, bytes)| Asset {
                path: path.as_str(),
                kind: *kind,
                bytes: *bytes,
            })
            .collect();
        let owned_media = load_resolved_media(target, &loaded.assets);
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

        let report = match unwrap_some_folder(
            &loaded.files,
            &root_name,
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
                collect_redundant_some: true,
                library_package: None,
                library_exports: None,
            },
            verify,
            false,
        ) {
            Ok(report) => report,
            Err(err) => {
                let lib_files = libraries.module_texts();
                return report_unwrap_some_error(
                    out,
                    asked.json,
                    err,
                    &loaded.files,
                    &lib_files,
                );
            }
        };

        total_scanned = total_scanned.saturating_add(report.files_scanned);
        let prefix = normalize_display(target);
        let prefix_trimmed = prefix.trim_end_matches('/');
        for mut change in report.files {
            let mut disk_path = target.to_path_buf();
            for part in change.path.split('/') {
                disk_path.push(part);
            }
            if multi_folder && !prefix_trimmed.is_empty() && prefix_trimmed != "." {
                change.path = format!("{prefix_trimmed}/{}", change.path);
            }
            let idx = disk_targets.len();
            disk_targets.push((disk_path, change.path.clone(), change.after.clone()));
            change.index = idx;
            combined_changes.push(change);
        }
    }

    combined_changes.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.index.cmp(&b.index)));
    let report = MigrateReport {
        codemod_id: "unwrap-some-v1",
        files_scanned: total_scanned,
        files: combined_changes,
        reviews: Vec::new(),
        markdown_blocks_scanned: 0,
        markdown_blocks_changed: 0,
    };

    if asked.write {
        for change in &report.files {
            if let Some((disk_path, shown, after)) = disk_targets.get(change.index)
                && let Err(said) = write_disk_file(disk_path, shown, after)
            {
                return said::say(out, asked.json, &[said]);
            }
        }
    }

    if asked.json {
        let _ = writeln!(out, "{}", report.to_json(asked.write));
    } else {
        let text = render_text(&report, &[], asked.write, asked.diff);
        let _ = out.write_all(text.as_bytes());
    }
    CLEAN
}

fn report_unwrap_some_error(
    out: &mut dyn Write,
    json: bool,
    err: UnwrapSomeError,
    files: &[(String, String)],
    lib_files: &[(String, String)],
) -> i32 {
    let all_files: Vec<(&str, &str)> = files
        .iter()
        .chain(lib_files.iter())
        .map(|(p, s)| (p.as_str(), s.as_str()))
        .collect();
    match err {
        UnwrapSomeError::BeforeCompileRefused(refused)
        | UnwrapSomeError::PostCompileRefused(refused) => {
            if json {
                let _ = writeln!(
                    out,
                    "{{\"codemod\":\"unwrap-some-v1\",\"error\":{},\"refused\":{}}}",
                    json_string("compilation failed"),
                    refused.json()
                );
            } else {
                let _ = out.write_all(refused.text(&all_files).as_bytes());
            }
        }
        other => {
            if json {
                let _ = writeln!(
                    out,
                    "{{\"codemod\":\"unwrap-some-v1\",\"error\":{}}}",
                    json_string(&other.to_string())
                );
            } else {
                let _ = writeln!(out, "Migration failed: {other}");
            }
        }
    }
    REFUSED
}

struct DiscoveredFile {
    display_path: String,
    disk_path: PathBuf,
    source: String,
}

fn collect_targets(paths: &[PathBuf], markdown: bool) -> Result<Vec<DiscoveredFile>, Vec<Said>> {
    let mut found: Vec<DiscoveredFile> = Vec::new();
    let mut errors: Vec<Said> = Vec::new();

    for path in paths {
        let shown = lossy(path.as_os_str());
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                errors.push(Said::about(
                    &said::NOT_FOUND,
                    shown.clone(),
                    format!("nothing is at `{shown}`"),
                ));
                continue;
            }
            Err(error) => {
                errors.push(Said::about(
                    &said::UNREADABLE,
                    shown.clone(),
                    format!("`{shown}` cannot be read: {error}"),
                ));
                continue;
            }
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.file_type().is_file() {
            if is_eligible_file(path, markdown) {
                match read_utf8(path, &shown) {
                    Ok(source) => found.push(DiscoveredFile {
                        display_path: normalize_display(path),
                        disk_path: path.clone(),
                        source,
                    }),
                    Err(said) => errors.push(said),
                }
            }
        } else if meta.file_type().is_dir() {
            walk_dir(path, path, markdown, &mut found, &mut errors);
        }
    }

    if !errors.is_empty() {
        errors.sort_by(|a, b| a.path().cmp(b.path()));
        return Err(errors);
    }
    found.sort_by(|a, b| a.display_path.cmp(&b.display_path));
    found.dedup_by(|a, b| a.disk_path == b.disk_path);
    if found.is_empty() {
        let label = paths
            .first()
            .map(|p| lossy(p.as_os_str()))
            .unwrap_or_default();
        return Err(vec![Said::about(
            &said::NO_FILES,
            label.clone(),
            format!("no eligible `.pr`{} files found under `{label}`", if markdown { " or `.md`" } else { "" }),
        )]);
    }
    Ok(found)
}

fn walk_dir(
    root: &Path,
    dir: &Path,
    markdown: bool,
    found: &mut Vec<DiscoveredFile>,
    errors: &mut Vec<Said>,
) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            let shown = lossy(dir.as_os_str());
            errors.push(Said::about(
                &said::UNREADABLE,
                shown.clone(),
                format!("`{shown}` cannot be read: {error}"),
            ));
            return;
        }
    };
    let mut items: Vec<_> = match entries.collect::<Result<Vec<_>, _>>() {
        Ok(items) => items,
        Err(error) => {
            let shown = lossy(dir.as_os_str());
            errors.push(Said::about(
                &said::UNREADABLE,
                shown.clone(),
                format!("`{shown}` cannot be read: {error}"),
            ));
            return;
        }
    };
    items.sort_by_key(fs::DirEntry::file_name);

    for entry in items {
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(error) => {
                let shown = lossy(path.as_os_str());
                errors.push(Said::about(
                    &said::UNREADABLE,
                    shown.clone(),
                    format!("`{shown}` cannot be read: {error}"),
                ));
                continue;
            }
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            let name = lossy(&entry.file_name());
            if SKIP_DIRS.contains(&name.as_str()) || name.starts_with("bazel-") {
                continue;
            }
            walk_dir(root, &path, markdown, found, errors);
        } else if file_type.is_file() && is_eligible_file(&path, markdown) {
            let display = path
                .strip_prefix(root)
                .map(normalize_display)
                .unwrap_or_else(|_| normalize_display(&path));
            let display = if root.as_os_str() == "." || root.as_os_str().is_empty() {
                display
            } else {
                format!("{}/{}", normalize_display(root).trim_end_matches('/'), display)
            };
            match read_utf8(&path, &display) {
                Ok(source) => found.push(DiscoveredFile {
                    display_path: display,
                    disk_path: path,
                    source,
                }),
                Err(said) => errors.push(said),
            }
        }
    }
}

fn is_eligible_file(path: &Path, markdown: bool) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    name.ends_with(".pr") || (markdown && name.ends_with(".md"))
}

fn normalize_display(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn read_utf8(path: &Path, shown: &str) -> Result<String, Said> {
    let bytes = fs::read(path).map_err(|error| {
        Said::about(
            &said::UNREADABLE,
            shown.to_owned(),
            format!("`{shown}` cannot be read: {error}"),
        )
    })?;
    String::from_utf8(bytes).map_err(|_| {
        Said::about(
            &said::NOT_TEXT,
            shown.to_owned(),
            format!("`{shown}` is not UTF-8 text"),
        )
    })
}

fn write_disk_file(disk_path: &Path, shown: &str, content: &str) -> Result<(), Said> {
    if let Ok(meta) = fs::symlink_metadata(disk_path)
        && meta.file_type().is_symlink()
    {
        return Err(Said::about(
            &said::NOT_WRITTEN,
            shown.to_owned(),
            format!("refusing to write through symbolic link `{shown}`"),
        ));
    }
    fs::write(disk_path, content.as_bytes()).map_err(|error| {
        Said::about(
            &said::NOT_WRITTEN,
            shown.to_owned(),
            format!("`{shown}` could not be written: {error}"),
        )
    })
}

fn check_no_new_parser_refusals(
    label: &str,
    before: &str,
    after: &str,
    verify_failures: &mut Vec<String>,
) {
    let mut prior: BTreeMap<(&'static str, String), usize> = BTreeMap::new();
    for refusal in parse_primer(before).refusals {
        let key = (refusal.id, refusal.message);
        let count = prior.entry(key).or_insert(0);
        *count = count.saturating_add(1);
    }
    let mut introduced: Vec<(&'static str, u32, String)> = Vec::new();
    for refusal in parse_primer(after).refusals {
        let key = (refusal.id, refusal.message.clone());
        match prior.get_mut(&key) {
            Some(remaining) if *remaining > 0 => {
                *remaining = remaining.saturating_sub(1);
            }
            _ => {
                introduced.push((refusal.id, refusal.at.start.line, refusal.message));
            }
        }
    }
    for (id, line, message) in introduced {
        verify_failures.push(format!(
            "{label}:{line}: codemod introduced parser refusal `{id}`: {message}"
        ));
    }
}

fn render_list(out: &mut dyn Write, json: bool) {
    let all = list_codemods();
    if json {
        let mut buf = String::from("{\"codemods\":[");
        for (i, cm) in all.iter().enumerate() {
            if i > 0 {
                buf.push(',');
            }
            let _ = write!(
                buf,
                "{{\"id\":{},\"summary\":{},\"description\":{}}}",
                json_string(cm.id()),
                json_string(cm.summary()),
                json_string(cm.description())
            );
        }
        buf.push_str("]}\n");
        let _ = out.write_all(buf.as_bytes());
    } else {
        let _ = writeln!(out, "Available Primer codemods:");
        for cm in all {
            let _ = writeln!(out, "  {:<18} {}", cm.id(), cm.summary());
        }
    }
}

fn render_text(
    report: &MigrateReport,
    verify_failures: &[String],
    wrote: bool,
    explicit_diff: bool,
) -> String {
    let mut out = String::new();
    let show_diff = explicit_diff || !wrote;
    if show_diff {
        for change in &report.files {
            out.push_str(&change.diff());
        }
    }
    if report.files.is_empty() {
        let _ = writeln!(
            out,
            "[{}] Scanned {} file(s); no changes needed.",
            report.codemod_id, report.files_scanned
        );
    } else {
        let verb = if wrote { "Updated" } else { "Would update" };
        let _ = writeln!(
            out,
            "[{}] {verb} {} of {} file(s) ({} edit(s)).",
            report.codemod_id,
            report.files.len(),
            report.files_scanned,
            report.total_edits()
        );
        if report.markdown_blocks_scanned > 0 {
            let _ = writeln!(
                out,
                "Markdown ```primer blocks: {} changed of {} scanned.",
                report.markdown_blocks_changed, report.markdown_blocks_scanned
            );
        }
        if !wrote && verify_failures.is_empty() {
            let _ = writeln!(out, "Re-run with `--write` to save changes.");
        }
    }

    if !report.reviews.is_empty() {
        let _ = writeln!(out, "\nManual review needed ({}):", report.reviews.len());
        for review in &report.reviews {
            let _ = writeln!(
                out,
                "  {}:{}:{} [{}] {}",
                review.file, review.at.start.line, review.at.start.column, review.code, review.message
            );
            if let Some(suggestion) = &review.suggestion {
                let _ = writeln!(out, "    suggestion: {suggestion}");
            }
        }
    }

    if !verify_failures.is_empty() {
        let _ = writeln!(out, "\nVerification failed ({}):", verify_failures.len());
        for failure in verify_failures {
            let _ = writeln!(out, "  {failure}");
        }
    }

    out
}
