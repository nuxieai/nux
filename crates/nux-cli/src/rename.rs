//! `nux rename <folder> <symbol> <new-name> [--write] [--diff] [--json]`
//!
//! Preview-first compiler-backed folder rename command powered by
//! [`primer_codemod::rename_folder`]. Prints unified diffs and semantic diff
//! verification by default without modifying disk; `--write` writes changes
//! only after full in-memory recompile, emission, scope-capture, and
//! `SemanticDiff` behavioral verification succeed.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use primer_codemod::{FileChange, RenameOptions, RenameRefusal, RenameReport, rename_folder};
use primer_compile::json_string;
use primer_compile::{Asset, ResolvedMedia};
use primer_folder::{
    AdmissionBudget, CatalogSpec, CompileOptions, Compiled, Folder, HostFeatures, ROOT,
};

use crate::check::{
    HEADER, LIB_FLAG, Loaded, OwnedResolvedMedia, PLATFORM_FLAG, ROOT_FLAG, STANDALONE_FLAG,
    ensure_folder, is_flag, load_excluding, load_external_libraries, load_resolved_media,
    parse_lib_arg, parse_platform_arg, resolve_cli_platform, twice, validate_model3d_assets,
};
use crate::manifest_config::{ProjectKind, TargetPlatform};
use crate::said::{self, Said};
use crate::{CLEAN, JSON, REFUSED, asks_help, json_asked, lossy, usage};

pub(crate) const USAGE: &str = "  nux rename <folder> <symbol> <new-name> [--write] [--diff] [--json]
             [--root <name>] [--lib <pkg>=<dir>]... [--standalone | --platform <standalone|nuxie>]
      Preview-first compiler-backed rename across all .pr and .test.pr files in
      <folder>. Expands shorthand props/fields, updates imports while preserving
      local `as` aliases, refuses reserved/shadowing/capture collisions and
      cross-shape spread projection changes, and verifies recompile + semantic
      equivalence before writing. Prints unified diff by default; pass --write
      to save verified changes in place.
      Exits 0 on success, 1 on refusal, and 2 when the command itself is wrong.
";

const WRITE_FLAG: &str = "--write";
const DIFF_FLAG: &str = "--diff";

struct Asked {
    folder: PathBuf,
    symbol: String,
    new_name: String,
    write: bool,
    diff: bool,
    json: bool,
    root: Option<String>,
    libs: Vec<(String, PathBuf)>,
    platform: Option<TargetPlatform>,
}

fn parse_args(args: &[OsString]) -> Result<Asked, Said> {
    let mut positionals: Vec<OsString> = Vec::new();
    let mut write = false;
    let mut diff = false;
    let mut json = false;
    let mut root: Option<String> = None;
    let mut libs: Vec<(String, PathBuf)> = Vec::new();
    let mut standalone_flag = false;
    let mut platform_flag: Option<TargetPlatform> = None;

    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == WRITE_FLAG {
            if write {
                return Err(twice(WRITE_FLAG));
            }
            write = true;
        } else if arg == DIFF_FLAG {
            if diff {
                return Err(twice(DIFF_FLAG));
            }
            diff = true;
        } else if arg == JSON {
            if json {
                return Err(twice(JSON));
            }
            json = true;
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
        } else if is_flag(arg) {
            return Err(Said::about_line(
                &said::UNKNOWN_FLAG,
                format!("`{}` is not a flag of `nux rename`", lossy(arg)),
            ));
        } else if positionals.len() >= 3 {
            return Err(Said::about_line(
                &said::EXTRA_ARGUMENT,
                format!("`{}` is an unexpected extra argument to `nux rename`", lossy(arg)),
            ));
        } else {
            positionals.push(arg.clone());
        }
    }

    let platform = resolve_cli_platform(standalone_flag, platform_flag)?;
    let mut iter = positionals.into_iter();
    let Some(folder_os) = iter.next() else {
        return Err(Said::about_line(
            &said::NO_FOLDER,
            "missing `<folder>`, `<symbol>`, and `<new-name>` arguments".to_owned(),
        ));
    };
    let Some(symbol_os) = iter.next() else {
        return Err(Said::about_line(
            &said::BAD_VALUE,
            "missing `<symbol>` and `<new-name>` arguments after `<folder>`".to_owned(),
        ));
    };
    let Some(new_name_os) = iter.next() else {
        return Err(Said::about_line(
            &said::BAD_VALUE,
            "missing `<new-name>` argument after `<symbol>`".to_owned(),
        ));
    };

    Ok(Asked {
        folder: PathBuf::from(folder_os),
        symbol: lossy(&symbol_os),
        new_name: lossy(&new_name_os),
        write,
        diff,
        json,
        root,
        libs,
        platform,
    })
}

pub(crate) fn run(args: &[OsString], out: &mut dyn Write) -> i32 {
    if asks_help(args) {
        usage(out);
        return CLEAN;
    }
    let asked = match parse_args(args) {
        Ok(asked) => asked,
        Err(said) => return said::say(out, json_asked(args), &[said]),
    };
    if let Err(said) = ensure_folder(&asked.folder) {
        return said::say(out, asked.json, &[said]);
    }
    let config = match crate::manifest_config::load_project_config(&asked.folder) {
        Ok(cfg) => cfg,
        Err(said) => return said::say(out, asked.json, &[said]),
    };
    if config.as_ref().is_some_and(|c| c.kind == ProjectKind::Lib) {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                "`nux rename` runs on an `[app]` folder, not a standalone `[lib]` package"
                    .to_owned(),
            )],
        );
    }
    let catalog = match &config {
        Some(cfg) => match cfg.resolve_catalog(asked.platform) {
            Ok(catalog) => catalog,
            Err(msg) => {
                return said::say(out, asked.json, &[Said::about_line(&said::BAD_VALUE, msg)]);
            }
        },
        None => match asked.platform {
            Some(TargetPlatform::Standalone) => CatalogSpec::STANDALONE,
            Some(TargetPlatform::Nuxie) | None => CatalogSpec::HOSTED,
        },
    };
    let budget = config.as_ref().map_or(AdmissionBudget::Mobile, |c| c.budget);
    let allow_hatches = config.as_ref().is_some_and(|c| c.host_hatches);
    let libraries = match load_external_libraries(&asked.folder, config.as_ref(), &asked.libs) {
        Ok(libraries) => libraries,
        Err(said) => return said::say(out, asked.json, &said),
    };
    let Loaded { files, assets } = match load_excluding(&asked.folder, &libraries.excluded_dirs) {
        Ok(loaded) => loaded,
        Err(said) => return said::say(out, asked.json, &said),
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
        .or_else(|| config.and_then(|c| c.root))
        .unwrap_or_else(|| ROOT.to_owned());

    let rows: Vec<Asset<'_>> = assets
        .iter()
        .map(|(path, kind, bytes)| Asset {
            path: path.as_str(),
            kind: *kind,
            bytes: *bytes,
        })
        .collect();
    let owned_media = load_resolved_media(&asked.folder, &assets);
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
    let cap_refs = cap_refs_storage.as_deref();
    let host_features = HostFeatures {
        allow_hatches,
        allow_host_modules: !module_tags.is_empty(),
        host_modules: &module_tags,
    };

    let options = RenameOptions {
        root: &root_name,
        assets: &rows,
        drawings: &drawings,
        media: &resolved_media,
        external,
        catalog,
        budget,
        host_features,
        targets: &target_refs,
        declared_capabilities: cap_refs,
    };

    let report = match rename_folder(&files, &options, &asked.symbol, &asked.new_name) {
        Ok(report) => report,
        Err(refusal) => {
            write_refusal(out, asked.json, &refusal, &files, &libraries.module_texts());
            return REFUSED;
        }
    };

    // Full folder compile check (shaders, scripts, drawings, model3d) on the
    // patched in-memory files before touching disk.
    let mut updated_files = files.clone();
    for change in &report.files {
        if let Some((_, text)) = updated_files.get_mut(change.index) {
            *text = change.after.clone();
        }
    }
    let updated_handed: Vec<(&str, &str)> = updated_files
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let folder_input = Folder {
        root: &root_name,
        header: HEADER,
        files: &updated_handed,
        assets: &rows,
        drawings: &drawings,
    };
    let folder_check = primer_folder::compile_with_options(
        &folder_input,
        CompileOptions {
            media: &resolved_media,
            packages: external,
            catalog,
            budget,
            host_features,
            targets: &target_refs,
            declared_capabilities: cap_refs,
        },
    );
    let folder_refused = match folder_check {
        Compiled::Refused(refused) => Some(refused),
        Compiled::Built(built) => validate_model3d_assets(&asked.folder, &built, &assets),
    };
    if let Some(refused) = folder_refused {
        let err = RenameRefusal::RecompileFailed(refused);
        write_refusal(
            out,
            asked.json,
            &err,
            &updated_files,
            &libraries.module_texts(),
        );
        return REFUSED;
    }

    if asked.write
        && let Err(said) = write_folder_files_atomically(&asked.folder, &report.files)
    {
        return said::say(out, asked.json, &[said]);
    }

    if asked.json {
        let json = render_ok_json(&report, asked.write);
        let _ = writeln!(out, "{json}");
    } else {
        let text = render_ok_text(&report, asked.write, asked.diff);
        let _ = out.write_all(text.as_bytes());
    }
    CLEAN
}

/// Stages all modified files into sibling temp files and commits them via
/// `fs::rename`, with pre-flight symlink/read-only validation and full
/// rollback of already-committed files if any write or rename fails.
fn write_folder_files_atomically(folder: &Path, changes: &[FileChange]) -> Result<(), Said> {
    let mut targets: Vec<(PathBuf, Option<fs::Permissions>, &FileChange)> =
        Vec::with_capacity(changes.len());

    // 1. Pre-flight validate every target path before touching disk.
    for change in changes {
        let disk_path = change
            .path
            .split('/')
            .fold(folder.to_path_buf(), |acc, part| acc.join(part));
        let perms = match fs::symlink_metadata(&disk_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(Said::about(
                        &said::NOT_WRITTEN,
                        change.path.clone(),
                        format!("refusing to write through symbolic link `{}`", change.path),
                    ));
                }
                if meta.permissions().readonly() {
                    return Err(Said::about(
                        &said::NOT_WRITTEN,
                        change.path.clone(),
                        format!(
                            "`{}` is read-only and cannot be written; no files were modified",
                            change.path
                        ),
                    ));
                }
                Some(meta.permissions())
            }
            Err(_) => None,
        };
        targets.push((disk_path, perms, change));
    }

    // 2. Stage every updated file to a unique sibling temporary file.
    let pid = std::process::id();
    let mut staged: Vec<(PathBuf, PathBuf, &FileChange)> = Vec::with_capacity(targets.len());
    for (idx, (disk_path, perms, change)) in targets.into_iter().enumerate() {
        let parent = disk_path.parent().unwrap_or(folder);
        let mut created: Option<(PathBuf, fs::File)> = None;
        for attempt in 0u32..64 {
            let candidate = parent.join(format!(".nux-rename-{pid}-{idx}-{attempt}.tmp"));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(file) => {
                    created = Some((candidate, file));
                    break;
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    cleanup_temp_files(&staged);
                    return Err(Said::about(
                        &said::NOT_WRITTEN,
                        change.path.clone(),
                        format!(
                            "`{}` could not be staged: {err}; no files were modified",
                            change.path
                        ),
                    ));
                }
            }
        }
        let Some((tmp_path, mut tmp_file)) = created else {
            cleanup_temp_files(&staged);
            return Err(Said::about(
                &said::NOT_WRITTEN,
                change.path.clone(),
                format!(
                    "`{}` could not allocate a staging file; no files were modified",
                    change.path
                ),
            ));
        };
        if let Err(err) = tmp_file
            .write_all(change.after.as_bytes())
            .and_then(|()| tmp_file.flush())
        {
            drop(tmp_file);
            let _ = fs::remove_file(&tmp_path);
            cleanup_temp_files(&staged);
            return Err(Said::about(
                &said::NOT_WRITTEN,
                change.path.clone(),
                format!(
                    "`{}` could not be written: {err}; no files were modified",
                    change.path
                ),
            ));
        }
        drop(tmp_file);
        if let Some(orig_perms) = perms {
            let _ = fs::set_permissions(&tmp_path, orig_perms);
        }
        staged.push((tmp_path, disk_path, change));
    }

    // 3. Commit every staged file via atomic same-filesystem rename; roll back
    //    any already-committed files if a later rename fails.
    let mut committed: Vec<(PathBuf, &FileChange)> = Vec::with_capacity(staged.len());
    let mut staged_iter = staged.into_iter();
    while let Some((tmp_path, disk_path, change)) = staged_iter.next() {
        if let Err(err) = fs::rename(&tmp_path, &disk_path) {
            let _ = fs::remove_file(&tmp_path);
            for (remaining_tmp, _, _) in staged_iter {
                let _ = fs::remove_file(&remaining_tmp);
            }
            for (prev_path, prev_change) in committed.into_iter().rev() {
                let _ = fs::write(&prev_path, prev_change.before.as_bytes());
            }
            return Err(Said::about(
                &said::NOT_WRITTEN,
                change.path.clone(),
                format!(
                    "`{}` could not be committed: {err}; earlier writes were rolled back",
                    change.path
                ),
            ));
        }
        committed.push((disk_path, change));
    }

    Ok(())
}

fn cleanup_temp_files(staged: &[(PathBuf, PathBuf, &FileChange)]) {
    for (tmp_path, _, _) in staged {
        let _ = fs::remove_file(tmp_path);
    }
}

fn refusal_tag(refusal: &RenameRefusal) -> &'static str {
    match refusal {
        RenameRefusal::InitialCompileFailed(_) => "initial_compile_failed",
        RenameRefusal::NotFound { .. } => "not_found",
        RenameRefusal::Ambiguous { .. } => "ambiguous",
        RenameRefusal::LibrarySymbol { .. } => "library_symbol",
        RenameRefusal::SameName { .. } => "same_name",
        RenameRefusal::InvalidIdentifier { .. } => "invalid_identifier",
        RenameRefusal::Collision { .. } => "collision",
        RenameRefusal::SpreadProjectionChanged { .. } => "spread_projection_changed",
        RenameRefusal::StaleSpan { .. } => "stale_span",
        RenameRefusal::PatchFailed { .. } => "patch_failed",
        RenameRefusal::RecompileFailed(_) => "recompile_failed",
        RenameRefusal::ScopeCapture { .. } => "scope_capture",
        RenameRefusal::BehavioralDrift { .. } => "behavioral_drift",
    }
}

fn write_refusal(
    out: &mut dyn Write,
    json: bool,
    refusal: &RenameRefusal,
    files: &[(String, String)],
    library_files: &[(String, String)],
) {
    if json {
        let mut buf = String::new();
        let _ = write!(
            buf,
            "{{\"ok\":false,\"wrote\":false,\"error\":{},\"message\":{}",
            json_string(refusal_tag(refusal)),
            json_string(&refusal.to_string()),
        );
        match refusal {
            RenameRefusal::InitialCompileFailed(refused)
            | RenameRefusal::RecompileFailed(refused) => {
                let _ = write!(buf, ",\"refused\":{}", refused.json());
            }
            RenameRefusal::Ambiguous { candidates, .. } => {
                buf.push_str(",\"candidates\":[");
                for (i, c) in candidates.iter().enumerate() {
                    if i > 0 {
                        buf.push(',');
                    }
                    let _ = write!(
                        buf,
                        "{{\"qualified_name\":{},\"kind\":{},\"file\":{},\"line\":{}}}",
                        json_string(&c.qualified_name),
                        json_string(c.kind),
                        json_string(&c.file),
                        c.line,
                    );
                }
                buf.push(']');
            }
            RenameRefusal::SpreadProjectionChanged { conflicts, .. } => {
                buf.push_str(",\"conflicts\":[");
                for (i, c) in conflicts.iter().enumerate() {
                    if i > 0 {
                        buf.push(',');
                    }
                    let _ = write!(
                        buf,
                        "{{\"file\":{},\"start\":{{\"line\":{},\"column\":{}}},\"end\":{{\"line\":{},\"column\":{}}},\"reason\":{}}}",
                        json_string(&c.file),
                        c.span.start.line,
                        c.span.start.column,
                        c.span.end.line,
                        c.span.end.column,
                        json_string(&c.reason),
                    );
                }
                buf.push(']');
            }
            RenameRefusal::BehavioralDrift { diff, .. } => {
                let _ = write!(buf, ",\"semantic_diff\":{}", diff.json());
            }
            _ => {}
        }
        buf.push('}');
        let _ = writeln!(out, "{buf}");
        return;
    }

    let handed: Vec<(&str, &str)> = files
        .iter()
        .chain(library_files.iter())
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let _ = writeln!(out, "{refusal}");
    match refusal {
        RenameRefusal::InitialCompileFailed(refused) | RenameRefusal::RecompileFailed(refused) => {
            let _ = out.write_all(refused.text(&handed).as_bytes());
        }
        RenameRefusal::BehavioralDrift { diff, .. } => {
            let _ = out.write_all(diff.text().as_bytes());
        }
        _ => {}
    }
}

fn render_ok_json(report: &RenameReport, wrote: bool) -> String {
    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"ok\":true,\"wrote\":{},\"symbol\":{{\"name\":{},\"qualified_name\":{},\"kind\":{},\"line\":{}}},\"old_name\":{},\"new_name\":{},\"new_qualified_name\":{},\"files_changed\":{},\"total_edits\":{},\"preserved_alias_refs\":{},\"files\":[",
        wrote,
        json_string(&report.symbol.name),
        json_string(&report.symbol.qualified_name),
        json_string(report.symbol.kind.as_str()),
        report.symbol.name_span.start.line,
        json_string(&report.old_name),
        json_string(&report.new_name),
        json_string(&report.new_qualified_name),
        report.files.len(),
        report.total_edits,
        report.preserved_alias_refs,
    );
    for (i, file) in report.files.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"path\":{},\"edits_applied\":{},\"diff\":{}}}",
            json_string(&file.path),
            file.edits_applied,
            json_string(&file.diff()),
        );
    }
    let _ = write!(out, "],\"semantic_diff\":{}}}", report.semantic_diff.json());
    out
}

fn render_ok_text(report: &RenameReport, wrote: bool, explicit_diff: bool) -> String {
    let mut out = String::new();
    let show_diff = explicit_diff || !wrote;
    if show_diff {
        for change in &report.files {
            out.push_str(&change.diff());
        }
    }
    let verb = if wrote { "Renamed" } else { "Would rename" };
    let _ = writeln!(
        out,
        "{verb} {} `{}` -> `{}` across {} file(s) ({} edit(s)).",
        report.symbol.kind.as_str(),
        report.symbol.qualified_name,
        report.new_qualified_name,
        report.files.len(),
        report.total_edits,
    );
    if report.preserved_alias_refs > 0 {
        let _ = writeln!(
            out,
            "Preserved {} local `as` import alias reference(s).",
            report.preserved_alias_refs
        );
    }
    let _ = writeln!(out, "Verified: compiles cleanly with zero behavioral drift.");
    if !wrote {
        let _ = writeln!(out, "Re-run with `--write` to save changes.");
    }
    out
}
