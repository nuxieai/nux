//! `nux fix <folder>`: applies machine-applicable Primer compiler fixes
//! (`Refusal::write` and `Warning::write`) across a folder in memory, printing
//! a dry-run diff by default or writing changes in place with `--write`.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use primer_codemod::fix::{DEFAULT_MAX_FIX_PASSES, FixOptions, FixReport, fix_folder};
use primer_compile::json_string;
use primer_compile::{Asset, ResolvedMedia};
use primer_folder::{AdmissionBudget, CatalogSpec, CompileOptions, Compiled, Folder, HostFeatures, ROOT};

use crate::check::{
    HEADER, LIB_FLAG, Loaded, OwnedResolvedMedia, PLATFORM_FLAG, ROOT_FLAG, STANDALONE_FLAG,
    ensure_folder, is_flag, load_excluding, load_external_libraries, load_resolved_media,
    parse_lib_arg, parse_platform_arg, resolve_cli_platform, twice, validate_model3d_assets,
};
use crate::manifest_config::{ProjectKind, TargetPlatform};
use crate::said::{self, Said};
use crate::{CLEAN, JSON, REFUSED, asks_help, json_asked, lossy, usage};

pub(crate) const USAGE: &str = "  nux fix <folder> [--write] [--diff] [--json] [--no-warnings] [--max-passes <n>]
          [--root <name>] [--lib <pkg>=<dir>]... [--standalone | --platform <standalone|nuxie>]
      Applies machine-applicable compiler fixes (refusals and warnings) to .pr
      files under the folder. Runs as a dry-run by default and prints unified
      diffs; pass --write to save changes in place.
      Exits 0 when the folder compiles cleanly after fixing, 1 when unfixable
      refusals remain, and 2 when the command itself is wrong.
";

const WRITE_FLAG: &str = "--write";
const DIFF_FLAG: &str = "--diff";
const NO_WARNINGS_FLAG: &str = "--no-warnings";
const MAX_PASSES_FLAG: &str = "--max-passes";

struct Asked {
    folder: PathBuf,
    write: bool,
    diff: bool,
    json: bool,
    include_warnings: bool,
    max_passes: usize,
    root: Option<String>,
    libs: Vec<(String, PathBuf)>,
    platform: Option<TargetPlatform>,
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
                "`nux fix` runs on an `[app]` folder; use `nux migrate syntax-fixes <dir>` for standalone `[lib]` files".to_owned(),
            )],
        );
    }
    let catalog = match &config {
        Some(cfg) => match cfg.resolve_catalog(asked.platform) {
            Ok(catalog) => catalog,
            Err(msg) => return said::say(out, asked.json, &[Said::about_line(&said::BAD_VALUE, msg)]),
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
        .map(|(path, kind, bytes)| Asset { path: path.as_str(), kind: *kind, bytes: *bytes })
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

    let options = FixOptions {
        root: &root_name,
        max_passes: asked.max_passes,
        include_warnings: asked.include_warnings,
        assets: &rows,
        drawings: &drawings,
        media: &resolved_media,
        external,
        catalog,
        budget,
        host_features: HostFeatures {
            allow_hatches,
            allow_host_modules: !module_tags.is_empty(),
            host_modules: &module_tags,
        },
        targets: &target_refs,
        declared_capabilities: cap_refs,
    };

    let mut report = fix_folder(&files, &options);

    let mut updated_files = files.clone();
    for change in &report.files {
        if let Some((_, text)) = updated_files.get_mut(change.index) {
            *text = change.after.clone();
        }
    }

    // Run full folder validation (shaders, scripts, drawings, model3d assets)
    // matching `nux check` without executing tests before reporting clean.
    if report.is_clean() {
        let handed: Vec<(&str, &str)> = updated_files
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect();
        let folder_input = Folder {
            root: &root_name,
            header: HEADER,
            files: &handed,
            assets: &rows,
            drawings: &drawings,
        };
        let compile_outcome = primer_folder::compile_with_options(
            &folder_input,
            CompileOptions {
                media: &resolved_media,
                packages: external,
                catalog,
                budget,
                host_features: HostFeatures {
                    allow_hatches,
                    allow_host_modules: !module_tags.is_empty(),
                    host_modules: &module_tags,
                },
                targets: &target_refs,
                declared_capabilities: cap_refs,
                library_package: None,
                library_exports: None,
            },
        );
        let extra_refused = match compile_outcome {
            Compiled::Refused(refused) => Some(refused),
            Compiled::Built(built) => validate_model3d_assets(&asked.folder, Some(&libraries), &built, &assets),
        };
        if let Some(refused) = extra_refused {
            report.remaining_refusals = refused
                .refusals
                .len()
                .saturating_add(refused.faults.len())
                .saturating_add(refused.more);
            report.still_refused = Some(refused);
        }
    }

    if asked.write {
        for change in &report.files {
            if let Err(said) = write_folder_file(&asked.folder, &change.path, &change.after) {
                return said::say(out, asked.json, &[said]);
            }
        }
    }

    if asked.json {
        let json = render_json(&report, asked.write);
        let _ = writeln!(out, "{json}");
    } else {
        let text = render_text(&report, &updated_files, &libraries.module_texts(), asked.write, asked.diff);
        let _ = out.write_all(text.as_bytes());
    }

    if report.is_clean() { CLEAN } else { REFUSED }
}

fn parse_args(args: &[OsString]) -> Result<Asked, Said> {
    let mut folder: Option<PathBuf> = None;
    let mut write = false;
    let mut diff = false;
    let mut json = false;
    let mut include_warnings = true;
    let mut max_passes = DEFAULT_MAX_FIX_PASSES;
    let mut max_passes_set = false;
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
        } else if arg == NO_WARNINGS_FLAG {
            if !include_warnings {
                return Err(twice(NO_WARNINGS_FLAG));
            }
            include_warnings = false;
        } else if arg == MAX_PASSES_FLAG {
            if max_passes_set {
                return Err(twice(MAX_PASSES_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let raw = lossy(value);
                    let parsed = raw.parse::<usize>().ok().filter(|&n| (1..=16).contains(&n));
                    let Some(n) = parsed else {
                        return Err(Said::about_line(
                            &said::BAD_VALUE,
                            format!("`{MAX_PASSES_FLAG}` takes a whole number from 1 to 16, not `{raw}`"),
                        ));
                    };
                    max_passes = n;
                    max_passes_set = true;
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{MAX_PASSES_FLAG}` has no pass count after it"),
                    ));
                }
            }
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
                format!("`{}` is not a flag of `nux fix`", lossy(arg)),
            ));
        } else if let Some(first) = &folder {
            return Err(Said::about_line(
                &said::EXTRA_ARGUMENT,
                format!("`{}` is named after the folder `{}`", lossy(arg), lossy(first.as_os_str())),
            ));
        } else {
            folder = Some(PathBuf::from(arg));
        }
    }

    let platform = resolve_cli_platform(standalone_flag, platform_flag)?;
    let Some(folder) = folder else {
        return Err(Said::about_line(&said::NO_FOLDER, "no folder is named".to_owned()));
    };
    Ok(Asked {
        folder,
        write,
        diff,
        json,
        include_warnings,
        max_passes,
        root,
        libs,
        platform,
    })
}

pub(crate) fn write_folder_file(folder: &Path, rel_path: &str, content: &str) -> Result<(), Said> {
    let disk_path = rel_path
        .split('/')
        .fold(folder.to_path_buf(), |acc, part| acc.join(part));
    if let Ok(meta) = fs::symlink_metadata(&disk_path)
        && meta.file_type().is_symlink()
    {
        return Err(Said::about(
            &said::NOT_WRITTEN,
            rel_path.to_owned(),
            format!("refusing to write through symbolic link `{rel_path}`"),
        ));
    }
    fs::write(&disk_path, content.as_bytes()).map_err(|error| {
        Said::about(
            &said::NOT_WRITTEN,
            rel_path.to_owned(),
            format!("`{rel_path}` could not be written: {error}"),
        )
    })
}

fn render_text(
    report: &FixReport,
    updated_files: &[(String, String)],
    library_files: &[(String, String)],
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
        let _ = writeln!(out, "No machine-applicable fixes to apply.");
    } else {
        let verb = if wrote { "Updated" } else { "Would update" };
        let _ = writeln!(
            out,
            "{verb} {} file(s) with {} fix(es) in {} pass(es).",
            report.files.len(),
            report.total_edits,
            report.passes
        );
        if !wrote {
            let _ = writeln!(out, "Re-run with `--write` to save changes.");
        }
    }
    if let Some(refused) = &report.still_refused {
        let handed: Vec<(&str, &str)> = updated_files
            .iter()
            .chain(library_files.iter())
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        let _ = writeln!(out, "\nRemaining refusals ({}):", report.remaining_refusals);
        out.push_str(&refused.text(&handed));
    }
    out
}

fn render_json(report: &FixReport, wrote: bool) -> String {
    let mut out = String::new();
    out.push('{');
    let _ = write!(
        out,
        "\"wrote\":{},\"clean\":{},\"passes\":{},\"files_changed\":{},\"total_edits\":{},\"remaining_refusals\":{},\"remaining_warnings\":{},\"files\":[",
        wrote,
        report.is_clean(),
        report.passes,
        report.files.len(),
        report.total_edits,
        report.remaining_refusals,
        report.remaining_warnings
    );
    for (i, file) in report.files.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"path\":{},\"edits_applied\":{}}}",
            json_string(&file.path),
            file.edits_applied
        );
    }
    out.push_str("]}");
    out
}
