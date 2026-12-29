//! `nux diff <before-dir> <after-dir> [--root <name>] [--lib <pkg>=<dir>]...
//!           [--standalone | --platform <standalone|nuxie>] [--json]`
//!
//! Compiles both Primer folders and reports per-entry semantic capability,
//! call, guard, state-write, navigation, and schema diffs (`primer_compile::diff`).

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

use primer_compile::{Asset, CheckOptions, ResolvedMedia, check_with_options, diff::diff_programs};
use primer_folder::{AdmissionBudget, CatalogSpec, HostFeatures, ROOT};

use crate::check::{
    LIB_FLAG, OwnedResolvedMedia, PLATFORM_FLAG, ROOT_FLAG, STANDALONE_FLAG, ensure_folder,
    is_flag, load_excluding, load_external_libraries, load_resolved_media, parse_lib_arg,
    parse_platform_arg, resolve_cli_platform, twice,
};
use crate::manifest_config::{ProjectKind, TargetPlatform, load_project_config};
use crate::said::{self, Said};
use crate::{CLEAN, JSON, REFUSED, asks_help, json_asked, lossy, usage};

pub(crate) const USAGE: &str = "  nux diff <before> <after> [--root <name>] [--lib <pkg>=<dir>]...
           [--standalone | --platform <standalone|nuxie>] [--json]
      Compiles two Primer folders and reports per-entry semantic capability,
      call, argument, guard, mutation, and schema diffs (ignoring whitespace,
      comments, declaration reordering, and local renames).
      Exits 0 on success, 1 if either folder fails compilation, and 2 when
      the command itself is wrong.
";

struct Asked {
    before: PathBuf,
    after: PathBuf,
    json: bool,
    root: Option<String>,
    libs: Vec<(String, PathBuf)>,
    platform: Option<TargetPlatform>,
}

fn asked(args: &[OsString]) -> Result<Asked, Said> {
    let mut folders: Vec<PathBuf> = Vec::new();
    let mut json = false;
    let mut root: Option<String> = None;
    let mut libs: Vec<(String, PathBuf)> = Vec::new();
    let mut standalone_flag = false;
    let mut platform_flag: Option<TargetPlatform> = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == JSON {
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
                format!("`{}` is not a flag of `nux diff`", lossy(arg)),
            ));
        } else if folders.len() >= 2 {
            return Err(Said::about_line(
                &said::EXTRA_ARGUMENT,
                format!("`{}` is an unexpected extra folder argument", lossy(arg)),
            ));
        } else {
            folders.push(PathBuf::from(arg));
        }
    }
    let platform = resolve_cli_platform(standalone_flag, platform_flag)?;
    let mut iter = folders.into_iter();
    let Some(before) = iter.next() else {
        return Err(Said::about_line(
            &said::NO_FOLDER,
            "missing `<before>` and `<after>` folders".to_owned(),
        ));
    };
    let Some(after) = iter.next() else {
        return Err(Said::about_line(
            &said::NO_FOLDER,
            "missing `<after>` folder".to_owned(),
        ));
    };
    Ok(Asked {
        before,
        after,
        json,
        root,
        libs,
        platform,
    })
}

pub(crate) struct CheckedFolder {
    pub(crate) checked: primer_compile::checked::Checked,
    pub(crate) files: Vec<(String, String)>,
    pub(crate) library_files: Vec<(String, String)>,
}

pub(crate) enum FolderCheckOutcome {
    Checked(CheckedFolder),
    Refused {
        refused: primer_compile::refusals::Refused,
        files: Vec<(String, String)>,
        library_files: Vec<(String, String)>,
    },
    CommandError(Vec<Said>),
}

pub(crate) fn check_folder_with_refs(
    folder: &Path,
    root_override: Option<&str>,
    cli_libs: &[(String, PathBuf)],
    platform: Option<TargetPlatform>,
    collect_refs: bool,
    command_label: &str,
) -> FolderCheckOutcome {
    if let Err(said) = ensure_folder(folder) {
        return FolderCheckOutcome::CommandError(vec![said]);
    }
    let config = match load_project_config(folder) {
        Ok(cfg) => cfg,
        Err(said) => return FolderCheckOutcome::CommandError(vec![said]),
    };
    if config.as_ref().is_some_and(|c| c.kind == ProjectKind::Lib) {
        return FolderCheckOutcome::CommandError(vec![Said::about_line(
            &said::BAD_VALUE,
            format!("`{command_label}` runs on `[app]` folders, not `[lib]` packages"),
        )]);
    }
    let catalog = match &config {
        Some(cfg) => match cfg.resolve_catalog(platform) {
            Ok(catalog) => catalog,
            Err(msg) => {
                return FolderCheckOutcome::CommandError(vec![Said::about_line(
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
        Err(said) => return FolderCheckOutcome::CommandError(said),
    };
    let loaded = match load_excluding(folder, &libraries.excluded_dirs) {
        Ok(loaded) => loaded,
        Err(said) => return FolderCheckOutcome::CommandError(said),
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

    let library_files = libraries.module_texts();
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
            collect_redundant_some: false,
            library_package: None,
            library_exports: None,
            collect_refs,
        },
        &root_name,
    ) {
        Ok(checked) => FolderCheckOutcome::Checked(CheckedFolder {
            checked,
            files: loaded.files,
            library_files,
        }),
        Err(refused) => FolderCheckOutcome::Refused {
            refused,
            files: loaded.files,
            library_files,
        },
    }
}

enum CheckFolderOutcome {
    Checked(primer_compile::checked::Checked),
    Refused(String),
    CommandError(Vec<Said>),
}

fn check_folder(
    folder: &Path,
    root_override: Option<&str>,
    cli_libs: &[(String, PathBuf)],
    platform: Option<TargetPlatform>,
    json: bool,
) -> CheckFolderOutcome {
    match check_folder_with_refs(folder, root_override, cli_libs, platform, false, "nux diff") {
        FolderCheckOutcome::Checked(done) => CheckFolderOutcome::Checked(done.checked),
        FolderCheckOutcome::Refused { refused, files, library_files } => {
            let all_files: Vec<(&str, &str)> = files
                .iter()
                .chain(library_files.iter())
                .map(|(path, text)| (path.as_str(), text.as_str()))
                .collect();
            let text = if json {
                format!("{}\n", refused.json())
            } else {
                refused.text(&all_files)
            };
            CheckFolderOutcome::Refused(text)
        }
        FolderCheckOutcome::CommandError(said) => CheckFolderOutcome::CommandError(said),
    }
}

pub(crate) fn run(args: &[OsString], out: &mut dyn Write) -> i32 {
    if asks_help(args) {
        usage(out);
        return CLEAN;
    }
    let asked = match asked(args) {
        Ok(asked) => asked,
        Err(said) => return said::say(out, json_asked(args), &[said]),
    };

    let before = match check_folder(
        &asked.before,
        asked.root.as_deref(),
        &asked.libs,
        asked.platform,
        asked.json,
    ) {
        CheckFolderOutcome::Checked(c) => c,
        CheckFolderOutcome::Refused(text) => {
            let _ = out.write_all(text.as_bytes());
            return REFUSED;
        }
        CheckFolderOutcome::CommandError(said) => return said::say(out, asked.json, &said),
    };
    let after = match check_folder(
        &asked.after,
        asked.root.as_deref(),
        &asked.libs,
        asked.platform,
        asked.json,
    ) {
        CheckFolderOutcome::Checked(c) => c,
        CheckFolderOutcome::Refused(text) => {
            let _ = out.write_all(text.as_bytes());
            return REFUSED;
        }
        CheckFolderOutcome::CommandError(said) => return said::say(out, asked.json, &said),
    };

    let diff = diff_programs(&before, &after);
    if asked.json {
        let _ = writeln!(out, "{}", diff.json());
    } else {
        let _ = out.write_all(diff.text().as_bytes());
    }
    CLEAN
}
