//! `nux check <folder> [--json] [--root <name>]`: compiles every `.pr`
//! file under a folder, runs its tests on the machine, and prints what the
//! compiler and the tests say. Tests are written in test files beside the
//! root's file, whose names end in `.test.pr` (`main.test.pr` beside
//! `main.pr`), read with every other file.
//!
//! The files are read as the compiler takes them ([`load`]): each `.pr`
//! file under the folder, in the folders under it too, by its path inside
//! the folder with `/` between its parts and `.pr` kept, in the order of
//! those paths. A symbolic link is never followed, so nothing outside the
//! folder is read. A file that cannot be read, or is not UTF-8, is
//! refused by the command, and then nothing is compiled. The compiler's
//! own limits on a path and a text are its to refuse: every file is handed
//! in as it is. Every other file of the folder is handed in beside them as
//! a row ([`primer_compile::Asset`]): its path, its kind by its name, its size
//! in bytes, and a picture's size in pixels read from its header
//! ([`listed`], [`primer_folder::asset_kind`]); what an `image` names is
//! checked against them. The drawings of the six icon sets are handed in
//! too, every one of them, so a `symbol` names any icon with nothing added
//! to the folder ([`crate::symbols::symbol_drawings`]).
//!
//! The root is the file `--root` names, by its path in the folder, or
//! [`primer_folder::ROOT`]. The folder is compiled as every host compiles
//! one ([`primer_folder::compile`]). A refused program prints the compiler's
//! text form or, with `--json`, its JSON form, as they are. A program that
//! compiles has its tests run ([`primer_folder::test`]): those that play a
//! person, and those that start with `call`, which run the steps beneath a
//! `send server` line. It prints what they found ([`tested`]), and what
//! the compiler warns about ([`primer_compile::warnings`]), which fails
//! nothing: the exit code is the same with a warning or without. A refused
//! program or a failing test ends the text form with one more line,
//! [`STUCK`], which names `nux note`; the JSON form has no such line.
//! Nothing is written but to standard output: no plan, and nothing in the
//! folder.
//!
//! [`tested`]: crate::tested

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use nux_bundle_verify::sha256_hex;
use primer_compile::library::{is_reserved_package_name, is_valid_package_name};
use primer_compile::refusals::Refused;
use primer_compile::warnings::Warnings;
use primer_compile::{Asset, AssetKind, Header, MediaSummaryRow, ResolvedMedia, ResolvedPoster};
use primer_folder::{
    AdmissionBudget, CatalogSpec, CompileOptions, Compiled, Folder, HEADER_BYTES, HostFeatures,
    MEDIA_LOCK_PATH, PackageAsset, PackageResolver, PackageSnapshot, ROOT, ResolvedPackageGraph,
    SCRIPT, SHADER, SOURCE, TestRunner, Tested, asset_kind, asset_kind_from_offset,
    media_asset_hash, media_asset_path, media_video_poster_hash, reads_header,
    resolve_package_graph, video_tail_offset,
};

use crate::glb_budget::{
    InspectedGlb, append_budget_warnings, model_geometry_counts, workspace_budget_warnings,
};
use crate::manifest_config::{
    DependencySpec, MANIFEST_FILE_NAME, MAX_CONFIG_BYTES, ProjectKind, TargetPlatform,
};
use crate::said::{self, Said};
use crate::tested;
use crate::{CLEAN, JSON, REFUSED, asks_help, json_asked, lossy, usage};

pub(crate) const USAGE: &str = concat!(
    "  nux check <folder> [--json] [--full [--against <baseline>] [--fail-on-explore]
            [--min-severity <error|warning|info>] [--only-mutations]
            [--max-branches <n>] [--max-depth <n>]]
            [--root <name>] [--filter <pattern>] [--lib <pkg>=<dir>]...
            [--standalone | --platform <standalone|nuxie>] [--strict-media] [--advisories]
      Compiles every .pr file under the folder, in the folders under it
      too, runs its tests, and prints what the compiler and the tests say:
      as text, or with --json as one JSON value. Pass --full to run the
      unified verification report (in-memory format check, single compile,
      stories, takes, bounded exploration, and optional --against <baseline>
      semantic diff). Tests are written in test
      files beside the root's file, named like main.test.pr. Use --filter
      <pattern> to run only tests or takes whose name matches the substring
      (case-insensitive). Every other file under the folder is handed in
      beside them, for an image to show, and media.lock resolves any chosen
      generated media present under .nuxie/media/. Pass --strict-media to
      fail when any nuxie/media step lacks resolved local media under
      .nuxie/media/ or is declared without being referenced by any reachable
      view, shader, canvas, or 3D scene. Pass --advisories to print
      non-blocking structural advisories (such as independent server reads).
      Symbolic links are not followed. The root is the file --root names, by
      its path in the folder without .pr, or main. External Primer `[lib]`
      packages configured in nux.toml `[dependencies]` or passed via repeatable
      `--lib <pkg>=<dir>` resolve `<pkg>` and `<pkg>/<module>` imports.
      With --standalone or --platform standalone (or `platform = \"standalone\"`
      in nux.toml), enforces the standalone compile-time gate (refusing `nuxie/*`
      cloud libraries, `server` declarations, `goal`, and away tasks).
      A ",
    primer_compile::warning_word!(),
    " is something the compiler found that fails nothing. It is
      printed with its fix, and the exit code is the same with it or
      without.
      Exits 0 when the program compiles and its tests pass, 1 when it is
      refused, a test fails, --strict-media finds unresolved or unused media, or
      --filter matches no test, and 2 when the command itself is wrong.
"
);

pub(crate) const TEST_USAGE: &str = "  nux test <folder> [--json] [--root <name>] [--filter <pattern>] [--lib <pkg>=<dir>]...
           [--standalone | --platform <standalone|nuxie>]
           [--explore [--strict-explore] [--fail-on-truncated]
            [--min-severity <error|warning|info>] [--only-mutations]
            [--max-depth <n>] [--max-branches <n>] [--max-enum-outcomes <n>]]
      Compiles the folder as nux check does (resolving media.lock assets under
      .nuxie/media/ when present), runs its tests and takes (filtered by
      --filter <pattern> when given), and lists each test's outcome.
      Pass --explore to run bounded deterministic failure-path exploration
      across passing stories (advisory by default; --strict-explore exits 1 on
      findings at or above --min-severity [default: warning], --only-mutations
      skips resource reads, and --fail-on-truncated exits 1 if any exploration
      budget truncates).
      Exits 0 when the program compiles and all selected tests pass, 1 when it
      is refused, a test fails, --filter matches no test, or strict explore
      gates fail, and 2 when the command itself is wrong.
";

/// What names the plan the check compiles. The plan is never written, and
/// nothing the compiler says depends on it.
pub const HEADER: Header<'static> = Header { app: "app", experience: "check", version: 1 };

/// The line a refused or failing check's text form ends with: the
/// command that records the stuck point, with the check's output attached.
pub const STUCK: &str = "Left without the next thing to write? Record it: `nux note <folder> \"<what happened>\"`\n";

/// The flag that names the root.
pub(crate) const ROOT_FLAG: &str = "--root";
/// The flag that filters tests and takes by case-insensitive name substring.
pub(crate) const FILTER_FLAG: &str = "--filter";
/// The repeatable flag binding an external `.pr` declaration library (`<pkg>=<dir>`).
pub(crate) const LIB_FLAG: &str = "--lib";
/// Shorthand flag targeting standalone compilation (`--platform standalone`).
pub(crate) const STANDALONE_FLAG: &str = "--standalone";
/// Explicit target platform flag (`standalone` or `nuxie`).
pub(crate) const PLATFORM_FLAG: &str = "--platform";
/// Fails `nux check` when any `nuxie/media` step lacks resolved media under `.nuxie/media/`.
pub(crate) const STRICT_MEDIA_FLAG: &str = "--strict-media";
/// Prints non-blocking compiler advisories (such as independent server-read groups) in `nux check`.
pub(crate) const ADVISORIES_FLAG: &str = "--advisories";
/// Enables the unified verification report on `nux check`.
pub(crate) const FULL_FLAG: &str = "--full";
/// Baseline folder compared against target under `nux check --full`.
pub(crate) const AGAINST_FLAG: &str = "--against";
/// Fails `nux check --full` when exploration finds issues at or above `--min-severity`.
pub(crate) const FAIL_ON_EXPLORE_FLAG: &str = "--fail-on-explore";
/// Enables bounded deterministic failure-path exploration in `nux test`.
pub(crate) const EXPLORE_FLAG: &str = "--explore";
/// Causes `nux test --explore` to exit 1 when any exploration finding at or above `--min-severity` is emitted.
pub(crate) const STRICT_EXPLORE_FLAG: &str = "--strict-explore";
/// Minimum severity tier (`error`, `warning`, `info`) for full repro output and `--strict-explore` gating.
pub(crate) const MIN_SEVERITY_FLAG: &str = "--min-severity";
/// Skips `resource` read exploration during `nux test --explore` to focus on `mutation` gaps.
pub(crate) const ONLY_MUTATIONS_FLAG: &str = "--only-mutations";
/// Causes `nux test --explore` to exit 1 when any exploration budget truncates.
pub(crate) const FAIL_ON_TRUNCATED_FLAG: &str = "--fail-on-truncated";
/// Max recursion depth for `nux test --explore` (default 2).
pub(crate) const MAX_DEPTH_FLAG: &str = "--max-depth";
/// Max branch budget per story for `nux test --explore` (default 64).
pub(crate) const MAX_BRANCHES_FLAG: &str = "--max-branches";
/// Max enum outcome cap per pending call for `nux test --explore` (default 16).
pub(crate) const MAX_ENUM_OUTCOMES_FLAG: &str = "--max-enum-outcomes";

/// Exploration configuration parsed from `nux test --explore` flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExploreConfig {
    pub(crate) options: nux_standalone_harness::ExploreOptions,
    pub(crate) strict_explore: bool,
    pub(crate) fail_on_truncated: bool,
    pub(crate) min_severity: nux_standalone_harness::ExploreSeverity,
}

/// Parses a `--platform <value>` argument into [`TargetPlatform`].
pub(crate) fn parse_platform_arg(raw: &str) -> Result<TargetPlatform, Said> {
    match raw {
        "standalone" => Ok(TargetPlatform::Standalone),
        "nuxie" => Ok(TargetPlatform::Nuxie),
        _ => Err(Said::about_line(
            &said::BAD_VALUE,
            format!("`{PLATFORM_FLAG}` takes `standalone` or `nuxie`, not `{raw}`"),
        )),
    }
}

/// Resolves `--standalone` and `--platform <standalone|nuxie>` flags, rejecting
/// combining both flags.
pub(crate) fn resolve_cli_platform(
    standalone_flag: bool,
    platform_flag: Option<TargetPlatform>,
) -> Result<Option<TargetPlatform>, Said> {
    match (standalone_flag, platform_flag) {
        (true, Some(_)) => Err(Said::about_line(
            &said::BAD_VALUE,
            format!(
                "`{STANDALONE_FLAG}` cannot be combined with `{PLATFORM_FLAG}` (use either `{STANDALONE_FLAG}` or `{PLATFORM_FLAG} <standalone|nuxie>`)"
            ),
        )),
        (true, None) => Ok(Some(TargetPlatform::Standalone)),
        (false, explicit) => Ok(explicit),
    }
}

/// External Primer `[lib]` packages resolved from `nux.toml` `[dependencies]`
/// and/or `--lib <pkg>=<dir>` overrides.
#[derive(Debug, Clone, Default)]
pub(crate) struct LoadedLibraries {
    pub(crate) graph: ResolvedPackageGraph,
    /// Canonical paths of dependency roots residing inside the app folder
    /// so local app file scanning does not double-load them as local files.
    pub(crate) excluded_dirs: Vec<PathBuf>,
    /// Exact verified on-disk file path for each canonical
    /// `@pkg/<package>/<rel_path>` asset in `graph.assets`.
    pub(crate) asset_paths: BTreeMap<String, PathBuf>,
}

impl LoadedLibraries {
    pub(crate) fn module_texts(&self) -> Vec<(String, String)> {
        self.graph
            .modules
            .iter()
            .map(|m| (m.specifier.clone(), m.text.clone()))
            .collect()
    }

    /// Resolves a canonical `@pkg/<package>/<rel_path>` drawn asset path back
    /// to its verified on-disk file inside the resolved `[lib]` package folder.
    pub(crate) fn resolve_drawn_asset(&self, canonical_path: &str) -> Option<PathBuf> {
        self.asset_paths.get(canonical_path).cloned()
    }
}

/// Parses one `--lib <pkg>=<dir>` flag value, rejecting reserved or malformed
/// package names and empty directory paths.
pub(crate) fn parse_lib_arg(raw: &str) -> Result<(String, PathBuf), Said> {
    let Some((pkg, dir)) = raw.split_once('=') else {
        return Err(Said::about_line(
            &said::BAD_VALUE,
            format!("`{LIB_FLAG}` expects `<pkg>=<dir>`, not `{raw}`"),
        ));
    };
    if is_reserved_package_name(pkg) {
        return Err(Said::about_line(
            &said::BAD_VALUE,
            format!("`{LIB_FLAG}`: package name `{pkg}` is reserved"),
        ));
    }
    if !is_valid_package_name(pkg) {
        return Err(Said::about_line(
            &said::BAD_VALUE,
            format!("`{LIB_FLAG}`: invalid package name `{pkg}`"),
        ));
    }
    if dir.trim().is_empty() {
        return Err(Said::about_line(
            &said::BAD_VALUE,
            format!("`{LIB_FLAG}`: package `{pkg}` path must not be empty"),
        ));
    }
    Ok((pkg.to_owned(), PathBuf::from(dir)))
}

struct DiskPackageResolver {
    root_id: String,
    canon_folder: PathBuf,
    cli_overrides: BTreeMap<String, PathBuf>,
    seen_roots: BTreeMap<String, PathBuf>,
    excluded_dirs: Vec<PathBuf>,
}

impl DiskPackageResolver {
    fn resolve_dir(&self, requester_id: &str, pkg: &str, spec: &DependencySpec) -> Result<PathBuf, String> {
        if requester_id == self.root_id
            && let Some(override_dir) = self.cli_overrides.get(pkg)
        {
            return Ok(override_dir.clone());
        }
        if let Some(rel) = &spec.path {
            return Ok(Path::new(requester_id).join(rel));
        }
        if let Some(override_dir) = self.cli_overrides.get(pkg) {
            return Ok(override_dir.clone());
        }
        Err(format!(
            "no `path` declared for `{pkg}` in `nux.toml` and no `{LIB_FLAG} {pkg}=<dir>` override was provided"
        ))
    }

    fn read_package_manifest(dir: &Path, pkg: &str) -> Result<String, String> {
        let manifest_path = dir.join(MANIFEST_FILE_NAME);
        let meta = fs::symlink_metadata(&manifest_path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                format!(
                    "package `{pkg}` directory `{}` is missing `{MANIFEST_FILE_NAME}` with a `[lib]` manifest",
                    lossy(dir.as_os_str())
                )
            } else {
                format!("cannot stat `{}`: {error}", lossy(manifest_path.as_os_str()))
            }
        })?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(format!(
                "`{}` must be a regular file (not a symlink or directory)",
                lossy(manifest_path.as_os_str())
            ));
        }
        if meta.len() > MAX_CONFIG_BYTES as u64 {
            return Err(format!(
                "`{}` exceeds {MAX_CONFIG_BYTES} bytes",
                lossy(manifest_path.as_os_str())
            ));
        }
        let bytes = fs::read(&manifest_path)
            .map_err(|error| format!("cannot read `{}`: {error}", lossy(manifest_path.as_os_str())))?;
        if bytes.len() > MAX_CONFIG_BYTES {
            return Err(format!(
                "`{}` exceeds {MAX_CONFIG_BYTES} bytes",
                lossy(manifest_path.as_os_str())
            ));
        }
        String::from_utf8(bytes)
            .map_err(|_| format!("`{}` is not valid UTF-8", lossy(manifest_path.as_os_str())))
    }
}

impl PackageResolver for DiskPackageResolver {
    fn resolve(
        &mut self,
        requester_id: &str,
        package_name: &str,
        spec: &DependencySpec,
    ) -> Result<PackageSnapshot, String> {
        let dir = self.resolve_dir(requester_id, package_name, spec)?;
        let shown = lossy(dir.as_os_str());
        let meta = fs::symlink_metadata(&dir).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                format!("package `{package_name}` directory `{shown}` does not exist")
            } else {
                format!("cannot read `{shown}`: {error}")
            }
        })?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "package `{package_name}` directory `{shown}` must not be a symbolic link"
            ));
        }
        if !meta.file_type().is_dir() {
            return Err(format!(
                "package `{package_name}` path `{shown}` is a file, not a folder"
            ));
        }
        let canon_dir = fs::canonicalize(&dir)
            .map_err(|error| format!("cannot canonicalize `{shown}`: {error}"))?;
        if self.canon_folder.starts_with(&canon_dir) {
            return Err(format!(
                "package `{package_name}` directory `{shown}` must not be or contain the app folder"
            ));
        }
        if let Some((other_pkg, _)) = self.seen_roots.iter().find(|(other_pkg, other_dir)| {
            other_pkg.as_str() != package_name
                && (canon_dir.starts_with(other_dir) || other_dir.starts_with(&canon_dir))
        }) {
            return Err(format!(
                "package `{package_name}` directory `{shown}` overlaps package `{other_pkg}`"
            ));
        }
        if canon_dir.starts_with(&self.canon_folder) && !self.excluded_dirs.contains(&canon_dir) {
            self.excluded_dirs.push(canon_dir.clone());
        }
        self.seen_roots
            .insert(package_name.to_owned(), canon_dir.clone());

        let manifest_toml = Self::read_package_manifest(&canon_dir, package_name)?;
        let mut found = Vec::new();
        let mut other_assets = Vec::new();
        let mut read_errors = Vec::new();
        walk_library(&canon_dir, &mut Vec::new(), &mut found, &mut other_assets, &mut read_errors);
        if let Some(first) = read_errors.first() {
            return Err(first.message().to_owned());
        }
        let mut files = Vec::with_capacity(found.len());
        for parts in found {
            match read(&canon_dir, &parts) {
                Ok((rel_path, text)) => files.push((rel_path, text)),
                Err(said) => return Err(said.message().to_owned()),
            }
        }
        let mut assets = Vec::new();
        for parts in other_assets {
            if let Some((rel_path, kind, bytes)) = listed(&canon_dir, &parts) {
                let sha256 = if bytes <= MAX_MEDIA_VERIFY_BYTES {
                    fs::read(on_disk(&canon_dir, &rel_path))
                        .ok()
                        .map(|raw| sha256_hex(&raw))
                } else {
                    None
                };
                assets.push(PackageAsset {
                    path: rel_path,
                    kind,
                    bytes,
                    sha256,
                });
            }
        }
        Ok(PackageSnapshot {
            canonical_id: lossy(canon_dir.as_os_str()),
            manifest_toml,
            files,
            assets,
        })
    }
}

/// Resolves external Primer `[lib]` packages configured in `nux.toml`
/// `[dependencies]` (resolved relative to `folder`) and CLI `--lib` overrides
/// (resolved relative to the current working directory).
pub(crate) fn load_external_libraries(
    folder: &Path,
    config: Option<&crate::manifest_config::ProjectConfig>,
    cli_libs: &[(String, PathBuf)],
) -> Result<LoadedLibraries, Vec<Said>> {
    let mut root_deps: BTreeMap<String, DependencySpec> = config
        .map(|cfg| cfg.dependencies.clone())
        .unwrap_or_default();
    let mut cli_overrides: BTreeMap<String, PathBuf> = BTreeMap::new();
    for (pkg, dir) in cli_libs {
        cli_overrides.insert(pkg.clone(), dir.clone());
        root_deps.entry(pkg.clone()).or_insert_with(|| DependencySpec {
            path: Some(lossy(dir.as_os_str())),
            version: None,
            sha256: None,
        });
    }
    if root_deps.is_empty() {
        return Ok(LoadedLibraries::default());
    }
    let canon_folder = fs::canonicalize(folder).map_err(|error| {
        vec![unreadable(lossy(folder.as_os_str()), &error.to_string())]
    })?;
    let mut excluded_dirs: Vec<PathBuf> = Vec::new();
    // Keep any vendored in-folder `nux.toml` dependency directories excluded from
    // local app scanning even when `--lib` overrides that package.
    if let Some(cfg) = config {
        for spec in cfg.dependencies.values() {
            if let Some(rel) = &spec.path
                && let Ok(canon) = fs::canonicalize(folder.join(rel))
                && canon != canon_folder
                && canon.starts_with(&canon_folder)
                && !excluded_dirs.contains(&canon)
            {
                excluded_dirs.push(canon);
            }
        }
    }
    let root_id = lossy(canon_folder.as_os_str());
    let root_host = config.and_then(|c| c.host.as_deref());
    let mut resolver = DiskPackageResolver {
        root_id: root_id.clone(),
        canon_folder,
        cli_overrides,
        seen_roots: BTreeMap::new(),
        excluded_dirs,
    };
    let graph = resolve_package_graph(&root_id, root_host, &root_deps, &mut resolver).map_err(
        |err| vec![Said::about_line(&said::BAD_VALUE, err.to_string())],
    )?;
    let mut asset_paths = BTreeMap::new();
    for asset in &graph.assets {
        if let Some(dir) = resolver.seen_roots.get(&asset.package) {
            asset_paths.insert(asset.canonical_path.clone(), on_disk(dir, &asset.rel_path));
        }
    }
    Ok(LoadedLibraries {
        graph,
        excluded_dirs: resolver.excluded_dirs,
        asset_paths,
    })
}

/// Walks an external library directory recursively without following symlinks,
/// collecting `.pr` source files in `found` and non-manifest package assets
/// (fonts, images, etc.) in `others`.
fn walk_library(
    folder: &Path,
    inside: &mut Found,
    found: &mut Vec<Found>,
    others: &mut Vec<Found>,
    refused: &mut Vec<Said>,
) {
    let at: PathBuf = inside.iter().fold(folder.to_path_buf(), |path, part| path.join(part));
    let entries = match fs::read_dir(&at) {
        Ok(entries) => entries,
        Err(error) => {
            refused.push(unreadable(named(folder, inside), &error.to_string()));
            return;
        }
    };
    let mut entries: Vec<_> = match entries.collect::<Result<Vec<_>, _>>() {
        Ok(entries) => entries,
        Err(error) => {
            refused.push(unreadable(named(folder, inside), &error.to_string()));
            return;
        }
    };
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name();
        let bytes = name.as_encoded_bytes();
        // Skip hidden dot-directories (e.g. `.git`, `.nuxie`) and `nux.toml`.
        if bytes.starts_with(b".") {
            continue;
        }
        let is_source = bytes.ends_with(SOURCE.as_bytes());
        let is_manifest = bytes == MANIFEST_FILE_NAME.as_bytes();
        inside.push(name);
        match entry.file_type() {
            Err(error) => refused.push(unreadable(joined(inside), &error.to_string())),
            Ok(kind) if kind.is_symlink() => {}
            Ok(kind) if kind.is_dir() => walk_library(folder, inside, found, others, refused),
            Ok(kind) if is_source => {
                if kind.is_file() {
                    found.push(inside.clone());
                } else {
                    refused.push(unreadable(joined(inside), "it is not a file"));
                }
            }
            Ok(kind) if kind.is_file() => {
                let is_root_manifest = inside.len() == 1 && is_manifest;
                if !is_root_manifest {
                    others.push(inside.clone());
                }
            }
            Ok(_) => {}
        }
        inside.pop();
    }
}

/// What the arguments of `check` or `test` ask for.
struct Asked {
    folder: PathBuf,
    json: bool,
    root: Option<String>,
    filter: Option<String>,
    libs: Vec<(String, PathBuf)>,
    platform: Option<TargetPlatform>,
    strict_media: bool,
    advisories: bool,
    explore: Option<ExploreConfig>,
    full: Option<crate::report::FullOptions>,
}

pub(crate) fn run(args: &[OsString], out: &mut dyn Write) -> i32 {
    run_with_runner(args, out, &nux_standalone_harness::StandaloneTestRunner)
}

pub(crate) fn run_test(args: &[OsString], out: &mut dyn Write) -> i32 {
    run_test_with_runner(args, out, &nux_standalone_harness::StandaloneTestRunner)
}

pub(crate) fn run_with_runner(args: &[OsString], out: &mut dyn Write, runner: &dyn TestRunner) -> i32 {
    run_command_with_runner(args, out, runner, false, "nux check")
}

pub(crate) fn run_test_with_runner(args: &[OsString], out: &mut dyn Write, runner: &dyn TestRunner) -> i32 {
    run_command_with_runner(args, out, runner, true, "nux test")
}

fn run_command_with_runner(
    args: &[OsString],
    out: &mut dyn Write,
    runner: &dyn TestRunner,
    list_tests: bool,
    command_name: &str,
) -> i32 {
    if asks_help(args) {
        usage(out);
        return CLEAN;
    }
    let asked = match asked(args, command_name, list_tests) {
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
    let is_lib = config.as_ref().is_some_and(|c| c.kind == ProjectKind::Lib);
    if is_lib && list_tests {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                "`nux test` runs on an `[app]` folder; run `nux check` to verify a `[lib]` package and its previews".to_owned(),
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
    let loaded = match load_excluding(&asked.folder, &libraries.excluded_dirs) {
        Ok(loaded) => loaded,
        Err(said) => return said::say(out, asked.json, &said),
    };
    if is_lib
        && let Some(exports) = config.as_ref().and_then(|c| c.exports.as_ref())
    {
        let mut missing = Vec::new();
        for (subpath, rel_pr) in exports {
            if !loaded.files.iter().any(|(path, _)| path == rel_pr) {
                missing.push(Said::about_line(
                    &said::BAD_VALUE,
                    format!("`[exports]` entry `{subpath}` targets `{rel_pr}`, which does not exist in this `[lib]` package"),
                ));
            }
        }
        if !missing.is_empty() {
            return said::say(out, asked.json, &missing);
        }
    }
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
    let lib_package_name = config.as_ref().and_then(|c| c.name.clone());
    let lib_exports: Option<Vec<(String, String)>> = config
        .as_ref()
        .and_then(|c| c.exports.as_ref())
        .map(|map| map.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    let root_override = asked.root.clone();
    let root_name = asked
        .root
        .or_else(|| config.and_then(|c| c.root))
        .unwrap_or_else(|| ROOT.to_string());
    if let Some(full) = asked.full {
        if is_lib {
            return said::say(
                out,
                asked.json,
                &[Said::about_line(
                    &said::BAD_VALUE,
                    "`nux check --full` runs on an `[app]` folder; run `nux check` to verify a `[lib]` package and its previews".to_owned(),
                )],
            );
        }
        return crate::report::run_full(
            loaded,
            libraries,
            &asked.folder,
            &root_name,
            root_override.as_deref(),
            &asked.libs,
            asked.platform,
            catalog,
            budget,
            allow_hatches,
            &host_modules,
            &targets,
            declared_capabilities.as_deref(),
            asked.json,
            asked.filter.as_deref(),
            asked.strict_media,
            full,
            runner,
            out,
        );
    }
    let checked = if is_lib {
        let pkg_name = lib_package_name.as_deref().unwrap_or(root_name.as_str());
        compiled_library(
            loaded,
            libraries,
            &asked.folder,
            pkg_name,
            lib_exports.as_deref(),
            &root_name,
            catalog,
            budget,
        )
    } else {
        compiled_with_libraries_and_runner(
            loaded,
            libraries,
            &asked.folder,
            &root_name,
            catalog,
            budget,
            allow_hatches,
            &host_modules,
            &targets,
            declared_capabilities.as_deref(),
            asked.json,
            asked.filter.as_deref(),
            list_tests,
            asked.strict_media,
            asked.advisories,
            asked.explore,
            runner,
        )
    };
    let (written, code) = said_of(&checked, asked.json);
    let _ = out.write_all(written.as_bytes());
    code
}

/// What `check` writes of what it found, as JSON or as text, and its exit
/// code: the text of a refused or failing check ends with [`STUCK`].
fn said_of(checked: &Checked, json: bool) -> (String, i32) {
    let written = match (json, checked.passed()) {
        (true, _) => checked.json(),
        (false, true) => checked.text(),
        (false, false) => format!("{}{STUCK}", checked.text()),
    };
    (written, if checked.passed() { CLEAN } else { REFUSED })
}

/// What a check of a folder found: the files it read, each as its path in
/// the folder and its text, and what the compiler and the tests said.
pub(crate) struct Checked {
    files: Vec<(String, String)>,
    library_files: Vec<(String, String)>,
    outcome: Outcome,
}

/// What the compiler said, and when it compiled the program, what its
/// tests found and what the compiler warns about, which fails nothing.
enum Outcome {
    Refused(Refused),
    Tested(Vec<Tested>, Warnings, Vec<MediaSummaryRow>, tested::ReportOptions),
}

/// A line of a file the check points at: a refusal's, a compiler fault's
/// or a failing step's, by the file's path in the folder (a shipped
/// library's by the path a `use` names) and the line, counted from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pointed {
    pub(crate) file: String,
    pub(crate) line: u32,
}

impl Checked {
    /// Whether the program compiles, every selected test passes, and (under
    /// `--strict-media`) every `nuxie/media` step resolves locally.
    pub(crate) fn passed(&self) -> bool {
        match &self.outcome {
            Outcome::Refused(_) => false,
            Outcome::Tested(tested, _, _, options) => {
                if options.filter.is_some() && tested.is_empty() {
                    false
                } else if options.strict_media
                    && (!options.missing_media.is_empty() || !options.unused_media_resources.is_empty())
                {
                    false
                } else if options.strict_explore
                    && options.explore_report.as_ref().is_some_and(|report| {
                        report.has_findings_at_or_above(options.explore_min_severity)
                    })
                {
                    false
                } else if options.fail_on_truncated
                    && options
                        .explore_report
                        .as_ref()
                        .is_some_and(|report| report.any_truncated)
                {
                    false
                } else {
                    primer_folder::passed(tested)
                }
            }
        }
    }

    /// The text form: the compiler's, or what the tests found.
    pub(crate) fn text(&self) -> String {
        match &self.outcome {
            Outcome::Refused(refused) => refused.text(&self.handed_with_libraries()),
            Outcome::Tested(tested, warnings, media, options) => tested::text(&self.handed(), tested, warnings, media, options),
        }
    }

    /// The JSON form: the compiler's, or what the tests found.
    pub(crate) fn json(&self) -> String {
        match &self.outcome {
            Outcome::Refused(refused) => format!("{}\n", refused.json()),
            Outcome::Tested(tested, warnings, media, options) => tested::json(tested, warnings, media, options),
        }
    }

    /// The lines the check points at, in the order it says them, each
    /// once: every refusal's and compiler fault's, or every failing step's.
    /// None when the check is clean.
    pub(crate) fn pointed(&self) -> Vec<Pointed> {
        let found: Vec<Pointed> = match &self.outcome {
            Outcome::Refused(refused) => {
                let refusals = refused.refusals.iter().map(|refusal| self.pointed_at(&refusal.file, refusal.at.start.line));
                let faults = refused.faults.iter().filter_map(|fault| fault.place.as_ref()).map(|spot| self.pointed_at(&spot.file, spot.at.start.line));
                refusals.chain(faults).collect()
            }
            Outcome::Tested(tested, _, _, options) => {
                let mut items: Vec<Pointed> = tested::failures(tested)
                    .map(|at| Pointed { file: at.file.clone(), line: at.line })
                    .collect();
                if options.strict_media {
                    for missing in &options.missing_media {
                        items.push(Pointed { file: missing.file.clone(), line: missing.line });
                    }
                    for unused in &options.unused_media_resources {
                        items.push(Pointed { file: unused.file.clone(), line: unused.line });
                    }
                }
                items
            }
        };
        let mut pointed: Vec<Pointed> = Vec::new();
        for one in found {
            if !pointed.contains(&one) {
                pointed.push(one);
            }
        }
        pointed
    }

    /// The text of the file at `path` in the folder, if the check read it.
    pub(crate) fn file(&self, path: &str) -> Option<&str> {
        self.files.iter().find(|(found, _)| found == path).map(|(_, text)| text.as_str())
    }

    /// A line the compiler points at, in a file it names without `.pr`:
    /// named by its path in the folder when the check read it, or as the
    /// compiler names it (a shipped library).
    fn pointed_at(&self, file: &str, line: u32) -> Pointed {
        let in_folder = format!("{file}{SOURCE}");
        let file = if self.file(&in_folder).is_some() { in_folder } else { file.to_string() };
        Pointed { file, line }
    }

    fn handed(&self) -> Vec<(&str, &str)> {
        self.files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect()
    }

    fn handed_with_libraries(&self) -> Vec<(&str, &str)> {
        self.files
            .iter()
            .chain(self.library_files.iter())
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect()
    }
}

/// Checks the folder at `folder` with the root `root_name`: reads its
/// files, compiles them, and runs their tests when they compile. What the
/// command refuses about the folder is given instead.
#[allow(dead_code)]
pub(crate) fn checked(folder: &Path, root_name: &str) -> Result<Checked, Vec<Said>> {
    ensure_folder(folder).map_err(|said| vec![said])?;
    let config = crate::manifest_config::load_project_config(folder).map_err(|said| vec![said])?;
    let libraries = load_external_libraries(folder, config.as_ref(), &[])?;
    let loaded = load_excluding(folder, &libraries.excluded_dirs)?;
    let catalog = config
        .as_ref()
        .map_or(CatalogSpec::HOSTED, |c| c.effective_catalog());
    let budget = config.as_ref().map_or(AdmissionBudget::Mobile, |c| c.budget);
    let allow_hatches = config.as_ref().is_some_and(|c| c.host_hatches);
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
    Ok(compiled_with_libraries(
        loaded,
        libraries,
        folder,
        root_name,
        catalog,
        budget,
        allow_hatches,
        &host_modules,
        &targets,
        declared_capabilities.as_deref(),
        false,
    ))
}

/// Compiles the files of `loaded`, read from `folder` by [`load`], with
/// its other files beside them and the root `root_name`, and runs their
/// tests when they compile.
#[allow(dead_code)]
pub(crate) fn compiled(loaded: Loaded, folder: &Path, root_name: &str) -> Checked {
    compiled_with_libraries(
        loaded,
        LoadedLibraries::default(),
        folder,
        root_name,
        CatalogSpec::HOSTED,
        AdmissionBudget::Mobile,
        false,
        &[],
        &[],
        None,
        false,
    )
}

#[allow(clippy::too_many_arguments, dead_code)]
pub(crate) fn compiled_with_libraries(
    loaded: Loaded,
    libraries: LoadedLibraries,
    folder: &Path,
    root_name: &str,
    catalog: CatalogSpec<'_>,
    budget: AdmissionBudget,
    allow_hatches: bool,
    host_modules: &[String],
    targets: &[String],
    declared_capabilities: Option<&[String]>,
    collect_properties: bool,
) -> Checked {
    compiled_with_libraries_and_runner(
        loaded,
        libraries,
        folder,
        root_name,
        catalog,
        budget,
        allow_hatches,
        host_modules,
        targets,
        declared_capabilities,
        collect_properties,
        None,
        false,
        false,
        false,
        None,
        &nux_standalone_harness::StandaloneTestRunner,
    )
}

/// Owned poster picture metadata resolved from a local asset under `.nuxie/media/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnedResolvedPoster {
    pub(crate) path: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) bytes: u64,
}

/// Owned form of [`ResolvedMedia`] resolved from `media.lock` against verified
/// local assets under `.nuxie/media/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnedResolvedMedia {
    pub(crate) recipe: String,
    pub(crate) chosen: String,
    pub(crate) path: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) bytes: u64,
    pub(crate) duration_ms: u64,
    pub(crate) poster: Option<OwnedResolvedPoster>,
}

impl OwnedResolvedMedia {
    pub(crate) fn as_resolved(&self) -> ResolvedMedia<'_> {
        ResolvedMedia {
            recipe: self.recipe.as_str(),
            chosen: self.chosen.as_str(),
            path: self.path.as_str(),
            width: self.width,
            height: self.height,
            bytes: self.bytes,
            duration_ms: self.duration_ms,
            poster: self.poster.as_ref().map(|poster| ResolvedPoster {
                path: poster.path.as_str(),
                width: poster.width,
                height: poster.height,
                bytes: poster.bytes,
            }),
        }
    }
}

fn is_hex64(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn strip_sha256(digest: &str) -> Option<&str> {
    digest.strip_prefix("sha256:").filter(|hash| is_hex64(hash))
}

/// Upper bound on local generated media blob size read for SHA-256 verification
/// (matches the compiler's 32 MiB per-asset ceiling so oversized files never
/// allocate unbounded memory during `media.lock` resolution).
const MAX_MEDIA_VERIFY_BYTES: u64 = 32 * 1024 * 1024;

fn bytes_match_media_extension(path: &str, bytes: &[u8]) -> bool {
    let ext = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => bytes.get(0..8) == Some(b"\x89PNG\r\n\x1a\n"),
        "jpg" | "jpeg" => bytes.get(0..3) == Some(&[0xFF, 0xD8, 0xFF]),
        "webp" => bytes.get(0..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
        "mp4" | "mov" => bytes.get(4..8) == Some(b"ftyp"),
        "webm" => bytes.get(0..4) == Some(&[0x1A, 0x45, 0xDF, 0xA3]),
        "glb" => bytes.get(0..4) == Some(b"glTF"),
        "mp3" | "wav" | "ogg" | "m4a" | "aac" | "flac" => {
            primer_folder::asset_kind(path, bytes) == AssetKind::Audio
        }
        _ => false,
    }
}

/// Resolves a forward-slash-separated relative Experience asset path onto
/// `folder` on the host filesystem.
pub(crate) fn on_disk(folder: &Path, path: &str) -> PathBuf {
    path.split('/')
        .fold(folder.to_path_buf(), |at, part| at.join(part))
}

fn verify_media_asset(
    folder: &Path,
    asset_path: &str,
    expected_hash: Option<&str>,
    cache: &mut BTreeMap<(String, Option<String>), bool>,
) -> bool {
    let key = (asset_path.to_owned(), expected_hash.map(str::to_owned));
    if let Some(&cached) = cache.get(&key) {
        return cached;
    }
    let ok = (|| {
        let disk_path = on_disk(folder, asset_path);
        let Ok(meta) = fs::symlink_metadata(&disk_path) else {
            return false;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() > MAX_MEDIA_VERIFY_BYTES {
            return false;
        }
        let Ok(bytes) = fs::read(&disk_path) else {
            return false;
        };
        if !bytes_match_media_extension(asset_path, &bytes) {
            return false;
        }
        expected_hash.is_none_or(|hash| sha256_hex(&bytes) == hash)
    })();
    cache.insert(key, ok);
    ok
}

/// Reads optional `media.lock` at the root of `folder` (without following
/// symlinks) and resolves every valid entry whose chosen media blob exists in
/// `assets` under `.nuxie/media/`, passes header & format validation, and
/// matches its declared SHA-256 digest on disk. Missing, malformed, or
/// digest-mismatched entries are never refused and fall back cleanly to
/// compiler stand-ins.
pub(crate) fn load_resolved_media(folder: &Path, assets: &[(String, AssetKind, u64)]) -> Vec<OwnedResolvedMedia> {
    let lock_path = folder.join(MEDIA_LOCK_PATH);
    let Ok(meta) = fs::symlink_metadata(&lock_path) else {
        return Vec::new();
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Vec::new();
    }
    let Ok(bytes) = fs::read(&lock_path) else {
        return Vec::new();
    };
    let Ok(serde_json::Value::Object(root)) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Vec::new();
    };
    let Some(serde_json::Value::Object(entries)) = root.get("entries") else {
        return Vec::new();
    };
    let mut verified_cache: BTreeMap<(String, Option<String>), bool> = BTreeMap::new();
    let mut resolved = Vec::new();
    for (recipe, raw) in entries {
        if !is_hex64(recipe) {
            continue;
        }
        let Some(chosen) = raw.get("chosen").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(chosen_hash) = strip_sha256(chosen) else {
            continue;
        };
        let preferred_path = raw
            .get("contentType")
            .and_then(serde_json::Value::as_str)
            .filter(|ct| !ct.is_empty())
            .map(|ct| media_asset_path(chosen_hash, ct));
        let matching_asset = preferred_path
            .as_deref()
            .and_then(|preferred| {
                assets.iter().find(|(path, kind, _)| {
                    path == preferred
                        && matches!(
                            kind,
                            AssetKind::Picture { .. }
                                | AssetKind::Video { .. }
                                | AssetKind::Model3d
                                | AssetKind::Audio
                        )
                        && verify_media_asset(folder, path, Some(chosen_hash), &mut verified_cache)
                })
            })
            .or_else(|| {
                assets.iter().find(|(path, kind, _)| {
                    media_asset_hash(path) == Some(chosen_hash)
                        && matches!(
                            kind,
                            AssetKind::Picture { .. }
                                | AssetKind::Video { .. }
                                | AssetKind::Model3d
                                | AssetKind::Audio
                        )
                        && verify_media_asset(folder, path, Some(chosen_hash), &mut verified_cache)
                })
            });
        let Some((asset_path, asset_kind, asset_bytes)) = matching_asset else {
            continue;
        };
        let (width, height, is_video) = match *asset_kind {
            AssetKind::Picture { width, height } => (width, height, false),
            AssetKind::Video { width, height } => (width, height, true),
            AssetKind::Model3d | AssetKind::Audio => (0, 0, false),
            _ => continue,
        };
        let duration_ms = raw
            .get("durationMs")
            .or_else(|| raw.get("duration_ms"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let poster = if is_video {
            let poster_hash = raw
                .get("poster")
                .and_then(serde_json::Value::as_str)
                .and_then(strip_sha256)
                .or_else(|| {
                    raw.get("posters")
                        .and_then(serde_json::Value::as_object)
                        .and_then(|map| map.get(chosen))
                        .and_then(serde_json::Value::as_str)
                        .and_then(strip_sha256)
                });
            let poster_asset = match poster_hash {
                Some(hash) => assets.iter().find(|(path, kind, _)| {
                    media_asset_hash(path) == Some(hash)
                        && matches!(kind, AssetKind::Picture { .. })
                        && verify_media_asset(folder, path, Some(hash), &mut verified_cache)
                }),
                None => assets.iter().find(|(path, kind, _)| {
                    media_video_poster_hash(path) == Some(chosen_hash)
                        && matches!(kind, AssetKind::Picture { .. })
                        && verify_media_asset(folder, path, None, &mut verified_cache)
                }),
            };
            poster_asset.and_then(|(path, kind, bytes)| match *kind {
                AssetKind::Picture { width, height } => Some(OwnedResolvedPoster {
                    path: path.clone(),
                    width,
                    height,
                    bytes: *bytes,
                }),
                _ => None,
            })
        } else {
            None
        };
        resolved.push(OwnedResolvedMedia {
            recipe: recipe.clone(),
            chosen: chosen.to_owned(),
            path: asset_path.clone(),
            width,
            height,
            bytes: *asset_bytes,
            duration_ms,
            poster,
        });
    }
    resolved.sort_by(|left, right| left.recipe.cmp(&right.recipe));
    resolved
}

pub(crate) fn resolve_source_file(files: &[(String, String)], file: &str) -> String {
    let with_ext = format!("{file}{SOURCE}");
    if files.iter().any(|(path, _)| path == &with_ext) {
        with_ext
    } else {
        file.to_owned()
    }
}

/// Compiles and validates a standalone `[lib]` folder (enforcing `[lib]`
/// declaration rules and verifying all `preview` blocks without running app
/// `.test.pr` stories).
#[allow(clippy::too_many_arguments)]
fn compiled_library(
    loaded: Loaded,
    libraries: LoadedLibraries,
    folder: &Path,
    package_name: &str,
    exports: Option<&[(String, String)]>,
    root_name: &str,
    catalog: CatalogSpec<'_>,
    budget: AdmissionBudget,
) -> Checked {
    let Loaded { files, assets } = loaded;
    let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let rows: Vec<Asset<'_>> = assets.iter().map(|(path, kind, bytes)| Asset { path: path.as_str(), kind: *kind, bytes: *bytes }).collect();
    let drawings = crate::symbols::symbol_drawings();
    let pkg_buffers = libraries.graph.buffers();
    let borrowed_pkgs = pkg_buffers.build(&libraries.graph);
    let external = borrowed_pkgs.as_external_packages();
    let export_pairs: Option<Vec<(&str, &str)>> =
        exports.map(|list| list.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect());
    let folder_input = Folder { root: root_name, header: HEADER, files: &handed, assets: &rows, drawings: &drawings };
    let outcome = match primer_folder::compile_library(
        &folder_input,
        package_name,
        CompileOptions {
            packages: external,
            catalog,
            budget,
            library_exports: export_pairs.as_deref(),
            ..CompileOptions::default()
        },
    ) {
        Compiled::Built(built) => match inspect_and_validate_model3d_assets(folder, Some(&libraries), &built, &assets) {
            Err(refused) => Outcome::Refused(refused),
            Ok(_) => Outcome::Tested(
                Vec::new(),
                built.warnings,
                built.media_summary,
                tested::ReportOptions::default(),
            ),
        },
        Compiled::Refused(refused) => Outcome::Refused(refused),
    };
    Checked {
        files,
        library_files: libraries.module_texts(),
        outcome,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn compiled_with_libraries_and_runner(
    loaded: Loaded,
    libraries: LoadedLibraries,
    folder: &Path,
    root_name: &str,
    catalog: CatalogSpec<'_>,
    budget: AdmissionBudget,
    allow_hatches: bool,
    host_modules: &[String],
    targets: &[String],
    declared_capabilities: Option<&[String]>,
    collect_properties: bool,
    filter: Option<&str>,
    list_tests: bool,
    strict_media: bool,
    show_advisories: bool,
    explore: Option<ExploreConfig>,
    runner: &dyn TestRunner,
) -> Checked {
    let Loaded { files, assets } = loaded;
    let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let rows: Vec<Asset<'_>> = assets.iter().map(|(path, kind, bytes)| Asset { path: path.as_str(), kind: *kind, bytes: *bytes }).collect();
    let owned_media = load_resolved_media(folder, &assets);
    let resolved_media: Vec<ResolvedMedia<'_>> = owned_media.iter().map(OwnedResolvedMedia::as_resolved).collect();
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
    let folder_input = Folder { root: root_name, header: HEADER, files: &handed, assets: &rows, drawings: &drawings };
    let outcome = match primer_folder::compile_with_options(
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
    ) {
        Compiled::Built(built) => match inspect_and_validate_model3d_assets(folder, Some(&libraries), &built, &assets) {
            Err(refused) => Outcome::Refused(refused),
            Ok(inspected_glbs) => {
                let glb_budget_warnings =
                    workspace_budget_warnings(&inspected_glbs, root_name, &built.media_steps);
                // Capture compiler-evaluated `nuxie/media` steps (retaining real
                // `media.lock`-resolved metadata), `media_summary`, unresolved steps,
                // and missing drawn video posters from the resolved-media compile
                // before re-compiling the stand-in build used for deterministic
                // `.test.pr` runs.
                let media_summary = built.media_summary.clone();
                let media_steps: Vec<primer_compile::MediaStep> = built
                    .media_steps
                    .iter()
                    .cloned()
                    .map(|mut step| {
                        step.file = resolve_source_file(&files, &step.file);
                        step
                    })
                    .collect();
                let unused_media_resources: Vec<primer_compile::UnusedMediaResource> = built
                    .unused_media_resources
                    .iter()
                    .cloned()
                    .map(|mut item| {
                        item.file = resolve_source_file(&files, &item.file);
                        item
                    })
                    .collect();
                let unused_components: Vec<primer_compile::UnusedComponent> = built
                    .unused_components
                    .iter()
                    .cloned()
                    .map(|mut item| {
                        item.file = resolve_source_file(&files, &item.file);
                        item
                    })
                    .collect();
                let server_read_advisories: Vec<primer_compile::ServerReadGroup> = built
                    .server_read_advisories
                    .iter()
                    .cloned()
                    .map(|mut group| {
                        group.file = resolve_source_file(&files, &group.file);
                        group
                    })
                    .collect();
                let svg_metrics = built.svg_metrics;
                let missing_media: Vec<tested::MissingMedia> = if strict_media {
                    let mut missing: Vec<tested::MissingMedia> = media_steps
                        .iter()
                        .filter(|step| step.chosen.is_none())
                        .map(|step| tested::MissingMedia {
                            key: step.key.clone(),
                            file: step.file.clone(),
                            line: step.line,
                            kind: tested::media_kind_name(step.kind),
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
                        missing.push(tested::MissingMedia {
                            key,
                            file,
                            line,
                            kind: "video poster",
                        });
                    }
                    missing
                } else {
                    Vec::new()
                };
                // Keep `.test.pr` execution deterministic and identical to hosted
                // publication checks (`nuxie-experience-authority/src/repo/nux.rs`):
                // validate resolved `media.lock` assets above, then run tests on the
                // stand-in build whenever any media step resolved to a chosen blob.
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
                    Compiled::Refused(refused) => Outcome::Refused(refused),
                    Compiled::Built(mut built) => {
                        let total_tests = built.tests.len();
                        if let Some(pattern) = filter {
                            let needle = pattern.to_lowercase();
                            built.tests.retain(|test| {
                                test.name.contains(pattern) || test.name.to_lowercase().contains(&needle)
                            });
                        }
                        let tested = if built.tests.is_empty() {
                            Vec::new()
                        } else if collect_properties {
                            primer_folder::test_with_properties_and_runner(&built, &handed, &label(folder), runner)
                        } else {
                            primer_folder::test_with_runner(&built, &handed, &label(folder), runner)
                        };
                        let explore_report = match explore {
                            Some(cfg) if !(filter.is_some() && tested.is_empty()) => {
                                let repro_path =
                                    nux_standalone_harness::synthetic_repro_path(root_name);
                                let base_files: Vec<(&str, &str)> = handed
                                    .iter()
                                    .copied()
                                    .filter(|(path, _)| !path.ends_with(".test.pr"))
                                    .collect();
                                Some(nux_standalone_harness::explore_folder_with_replayer(
                                    &built,
                                    &handed,
                                    None,
                                    cfg.options,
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
                                ))
                            }
                            _ => None,
                        };
                        let report = tested::ReportOptions {
                            filter: filter.map(str::to_owned),
                            total_tests,
                            list_tests,
                            strict_media,
                            missing_media,
                            unused_media_resources,
                            unused_components,
                            svg_metrics,
                            media_steps,
                            explore_report,
                            strict_explore: explore.is_some_and(|cfg| cfg.strict_explore),
                            explore_min_severity: explore
                                .map_or(nux_standalone_harness::ExploreSeverity::Warning, |cfg| {
                                    cfg.min_severity
                                }),
                            fail_on_truncated: explore.is_some_and(|cfg| cfg.fail_on_truncated),
                            show_advisories,
                            server_read_advisories,
                        };
                        let mut warnings = built.warnings;
                        append_budget_warnings(&mut warnings, glb_budget_warnings);
                        Outcome::Tested(tested, warnings, media_summary, report)
                    }
                }
            }
        },
        Compiled::Refused(refused) => Outcome::Refused(refused),
    };
    Checked { files, library_files: libraries.module_texts(), outcome }
}

/// Stand-in paths for unresolved `nuxie/media` `model3d(...)` steps that do
/// not correspond to any real file present in `folder_assets`.
pub(crate) fn unresolved_model3d_standins<'a>(
    built: &'a primer_folder::Built,
    folder_assets: &[(String, AssetKind, u64)],
) -> BTreeSet<&'a str> {
    let folder_asset_paths: BTreeSet<&str> = folder_assets
        .iter()
        .map(|(path, _, _)| path.as_str())
        .collect();
    built
        .media_steps
        .iter()
        .filter(|step| {
            step.kind == primer_compile::MediaKind::Model3d
                && step.chosen.is_none()
                && !folder_asset_paths.contains(step.address.as_str())
        })
        .map(|step| step.address.as_str())
        .collect()
}

/// Validates every referenced `.glb` 3D model in `built` (both shipped views
/// and recording artboards) using the full `nux_model3d::read` parser so
/// structurally valid `.glb` containers with corrupt glTF JSON, accessors, or
/// buffers fail `nux check` immediately, and returns deduplicated geometry and
/// byte-size metadata for non-blocking 120 Hz budget advisories.
pub(crate) fn inspect_and_validate_model3d_assets(
    folder: &Path,
    libraries: Option<&LoadedLibraries>,
    built: &primer_folder::Built,
    folder_assets: &[(String, AssetKind, u64)],
) -> Result<Vec<InspectedGlb>, Refused> {
    use primer_compile::refusals::{Refusal, Stage};
    use primer_compile::syntax::{Pos, Span};
    use primer_folder::SceneAsset;

    let mut seen_paths = BTreeSet::new();
    let mut seen_verified_media_hashes: BTreeMap<String, usize> = BTreeMap::new();
    let unresolved = unresolved_model3d_standins(built, folder_assets);
    let mut refusals = Vec::new();
    let mut inspected: Vec<InspectedGlb> = Vec::new();
    let push_refusal = |refusals: &mut Vec<Refusal>, path: &str, err: String| {
        refusals.push(Refusal {
            id: "asset.kind",
            file: path.to_owned(),
            at: Span::new(Pos::new(1, 1), Pos::new(1, 1)),
            message: format!("3D model `{path}` failed to parse as glTF 2.0: {err}"),
            write: None,
            fix: "Provide a valid binary glTF 2.0 (`.glb`) file.".to_owned(),
            also: Vec::new(),
            repeats: 0,
            written: None,
            path: Vec::new(),
            ways: 1,
        });
    };
    let all_assets = built
        .scene_assets
        .iter()
        .chain(built.recordings.iter().flat_map(|rec| rec.artboard.assets.iter()));
    for asset in all_assets {
        let SceneAsset::Model3d { path } = asset else {
            continue;
        };
        if unresolved.contains(path.as_str()) {
            continue;
        }
        if !seen_paths.insert(path.as_str()) {
            continue;
        }
        let disk_path = libraries
            .and_then(|libs| libs.resolve_drawn_asset(path))
            .unwrap_or_else(|| on_disk(folder, path));
        match fs::read(&disk_path) {
            Ok(bytes) => {
                // Reject non-GLB payloads (e.g. text `.gltf` renamed `.glb`) before
                // running full glTF 2.0 parsing; when the container magic is valid,
                // parse once and reuse the model for budget inspection.
                let parsed = if bytes.get(0..4) != Some(b"glTF") {
                    Err(primer_folder::validate_model3d_asset(&bytes)
                        .err()
                        .unwrap_or_else(|| {
                            "3D model does not start with the binary glTF (`glTF`) header".to_owned()
                        }))
                } else {
                    nux_model3d::read(&bytes)
                        .map_err(|err| format!("3D model `.glb` failed glTF 2.0 validation: {err}"))
                };
                match parsed {
                    Ok(model) => {
                        // Every distinct path is validated above; only deduplicate
                        // budget accounting by hash when the path is a verified
                        // content-addressed `.nuxie/media/<sha256>.*` blob whose
                        // bytes actually match that digest, preserving all alias
                        // paths so resolved `nuxie/media` step provenance is retained.
                        let verified_hash = media_asset_hash(path)
                            .filter(|hash| sha256_hex(&bytes) == *hash)
                            .map(str::to_owned);
                        if let Some(hash) = verified_hash {
                            if let Some(&existing_idx) = seen_verified_media_hashes.get(&hash) {
                                if let Some(entry) = inspected.get_mut(existing_idx)
                                    && !entry.aliases.iter().any(|alias| alias == path)
                                {
                                    entry.aliases.push(path.clone());
                                }
                            } else {
                                let (_, triangles) = model_geometry_counts(&model);
                                let file_bytes = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                                let idx = inspected.len();
                                seen_verified_media_hashes.insert(hash, idx);
                                inspected.push(InspectedGlb {
                                    path: path.clone(),
                                    aliases: Vec::new(),
                                    triangles,
                                    bytes: file_bytes,
                                });
                            }
                        } else {
                            let (_, triangles) = model_geometry_counts(&model);
                            let file_bytes = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                            inspected.push(InspectedGlb {
                                path: path.clone(),
                                aliases: Vec::new(),
                                triangles,
                                bytes: file_bytes,
                            });
                        }
                    }
                    Err(err) => push_refusal(&mut refusals, path, err),
                }
            }
            Err(err) => push_refusal(&mut refusals, path, err.to_string()),
        }
    }
    if refusals.is_empty() {
        Ok(inspected)
    } else {
        Err(Refused {
            refusals,
            faults: Vec::new(),
            more: 0,
            stage: Stage::Checking,
            ran_out: false,
        })
    }
}

/// Validates every referenced `.glb` 3D model in `built` (both shipped views
/// and recording artboards) using the full `nux_model3d::read` parser so
/// structurally valid `.glb` containers with corrupt glTF JSON, accessors, or
/// buffers fail `nux check` / `nux fix` immediately.
pub(crate) fn validate_model3d_assets(
    folder: &Path,
    libraries: Option<&LoadedLibraries>,
    built: &primer_folder::Built,
    folder_assets: &[(String, AssetKind, u64)],
) -> Option<Refused> {
    inspect_and_validate_model3d_assets(folder, libraries, built, folder_assets).err()
}

/// What names the Experience in a failing test's text: the folder's own
/// name, or the folder as it was named when it has none of its own
/// (`.`, or a name that cannot be resolved).
pub(crate) fn label(folder: &Path) -> String {
    let own = |path: &Path| path.file_name().map(lossy);
    own(folder).or_else(|| fs::canonicalize(folder).ok().and_then(|path| own(&path))).unwrap_or_else(|| lossy(folder.as_os_str()))
}

fn parse_positive_usize(flag: &str, raw: &str) -> Result<usize, Said> {
    match raw.parse::<usize>() {
        Ok(value) if value >= 1 => Ok(value),
        _ => Err(Said::about_line(
            &said::BAD_VALUE,
            format!("`{flag}` takes a positive integer, not `{raw}`"),
        )),
    }
}

/// The arguments of `check` or `test`: one folder, `--json`, `--root <name>`,
/// `--filter <pattern>`, repeatable `--lib <pkg>=<dir>`, and
/// `--standalone` / `--platform`, in any order.
fn asked(args: &[OsString], command_name: &str, allow_explore: bool) -> Result<Asked, Said> {
    let (mut folder, mut json, mut root, mut filter): (Option<PathBuf>, bool, Option<String>, Option<String>) = (None, false, None, None);
    let mut libs: Vec<(String, PathBuf)> = Vec::new();
    let mut standalone_flag = false;
    let mut platform_flag: Option<TargetPlatform> = None;
    let mut strict_media = false;
    let mut advisories = false;
    let mut full_flag = false;
    let mut against: Option<PathBuf> = None;
    let mut fail_on_explore = false;
    let mut explore_flag = false;
    let mut strict_explore = false;
    let mut fail_on_truncated = false;
    let mut only_mutations = false;
    let mut min_severity: Option<nux_standalone_harness::ExploreSeverity> = None;
    let mut max_depth: Option<usize> = None;
    let mut max_branches: Option<usize> = None;
    let mut max_enum_outcomes: Option<usize> = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == JSON {
            if json {
                return Err(twice(JSON));
            }
            json = true;
        } else if arg == STRICT_MEDIA_FLAG {
            if strict_media {
                return Err(twice(STRICT_MEDIA_FLAG));
            }
            strict_media = true;
        } else if !allow_explore && arg == ADVISORIES_FLAG {
            if advisories {
                return Err(twice(ADVISORIES_FLAG));
            }
            advisories = true;
        } else if !allow_explore && arg == FULL_FLAG {
            if full_flag {
                return Err(twice(FULL_FLAG));
            }
            full_flag = true;
        } else if !allow_explore && arg == AGAINST_FLAG {
            if against.is_some() {
                return Err(twice(AGAINST_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => against = Some(PathBuf::from(value)),
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{AGAINST_FLAG}` has no baseline folder after it"),
                    ));
                }
            }
        } else if !allow_explore && arg == FAIL_ON_EXPLORE_FLAG {
            if fail_on_explore {
                return Err(twice(FAIL_ON_EXPLORE_FLAG));
            }
            fail_on_explore = true;
        } else if allow_explore && arg == EXPLORE_FLAG {
            if explore_flag {
                return Err(twice(EXPLORE_FLAG));
            }
            explore_flag = true;
        } else if allow_explore && arg == STRICT_EXPLORE_FLAG {
            if strict_explore {
                return Err(twice(STRICT_EXPLORE_FLAG));
            }
            strict_explore = true;
        } else if allow_explore && arg == FAIL_ON_TRUNCATED_FLAG {
            if fail_on_truncated {
                return Err(twice(FAIL_ON_TRUNCATED_FLAG));
            }
            fail_on_truncated = true;
        } else if arg == ONLY_MUTATIONS_FLAG {
            if only_mutations {
                return Err(twice(ONLY_MUTATIONS_FLAG));
            }
            only_mutations = true;
        } else if arg == MIN_SEVERITY_FLAG {
            if min_severity.is_some() {
                return Err(twice(MIN_SEVERITY_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let raw = lossy(value);
                    match nux_standalone_harness::ExploreSeverity::parse(&raw) {
                        Some(level) => min_severity = Some(level),
                        None => {
                            return Err(Said::about_line(
                                &said::BAD_VALUE,
                                format!(
                                    "`{MIN_SEVERITY_FLAG}` takes `error`, `warning`, or `info`, not `{raw}`"
                                ),
                            ));
                        }
                    }
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!(
                            "`{MIN_SEVERITY_FLAG}` has no severity (`error`, `warning`, or `info`) after it"
                        ),
                    ));
                }
            }
        } else if arg == MAX_DEPTH_FLAG {
            if max_depth.is_some() {
                return Err(twice(MAX_DEPTH_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => max_depth = Some(parse_positive_usize(MAX_DEPTH_FLAG, &lossy(value))?),
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{MAX_DEPTH_FLAG}` has no integer after it"),
                    ));
                }
            }
        } else if arg == MAX_BRANCHES_FLAG {
            if max_branches.is_some() {
                return Err(twice(MAX_BRANCHES_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    max_branches = Some(parse_positive_usize(MAX_BRANCHES_FLAG, &lossy(value))?)
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{MAX_BRANCHES_FLAG}` has no integer after it"),
                    ));
                }
            }
        } else if allow_explore && arg == MAX_ENUM_OUTCOMES_FLAG {
            if max_enum_outcomes.is_some() {
                return Err(twice(MAX_ENUM_OUTCOMES_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    max_enum_outcomes =
                        Some(parse_positive_usize(MAX_ENUM_OUTCOMES_FLAG, &lossy(value))?)
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{MAX_ENUM_OUTCOMES_FLAG}` has no integer after it"),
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
                    return Err(Said::about_line(&said::NO_VALUE, format!("`{ROOT_FLAG}` has no name after it")));
                }
            }
        } else if arg == FILTER_FLAG {
            if filter.is_some() {
                return Err(twice(FILTER_FLAG));
            }
            match rest.next().filter(|pattern| !is_flag(pattern)) {
                Some(pattern) => {
                    let pattern = lossy(pattern);
                    if pattern.trim().is_empty() {
                        return Err(Said::about_line(
                            &said::BAD_VALUE,
                            format!("`{FILTER_FLAG}` takes a non-empty test name pattern"),
                        ));
                    }
                    filter = Some(pattern);
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{FILTER_FLAG}` has no test name pattern after it"),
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
                    return Err(Said::about_line(&said::NO_VALUE, format!("`{LIB_FLAG}` has no `<pkg>=<dir>` after it")));
                }
            }
        } else if is_flag(arg) {
            return Err(Said::about_line(&said::UNKNOWN_FLAG, format!("`{}` is not a flag of `{command_name}`", lossy(arg))));
        } else if let Some(first) = &folder {
            let message = format!("`{}` is named after the folder `{}`", lossy(arg), lossy(first.as_os_str()));
            return Err(Said::about_line(&said::EXTRA_ARGUMENT, message));
        } else {
            folder = Some(PathBuf::from(arg));
        }
    }
    let platform = resolve_cli_platform(standalone_flag, platform_flag)?;
    if allow_explore && !explore_flag {
        let orphan = if strict_explore {
            Some(STRICT_EXPLORE_FLAG)
        } else if fail_on_truncated {
            Some(FAIL_ON_TRUNCATED_FLAG)
        } else if only_mutations {
            Some(ONLY_MUTATIONS_FLAG)
        } else if min_severity.is_some() {
            Some(MIN_SEVERITY_FLAG)
        } else if max_depth.is_some() {
            Some(MAX_DEPTH_FLAG)
        } else if max_branches.is_some() {
            Some(MAX_BRANCHES_FLAG)
        } else if max_enum_outcomes.is_some() {
            Some(MAX_ENUM_OUTCOMES_FLAG)
        } else {
            None
        };
        if let Some(flag) = orphan {
            return Err(Said::about_line(
                &said::BAD_VALUE,
                format!("`{flag}` requires `{EXPLORE_FLAG}`"),
            ));
        }
    }
    if !allow_explore && !full_flag {
        let orphan = if against.is_some() {
            Some(AGAINST_FLAG)
        } else if fail_on_explore {
            Some(FAIL_ON_EXPLORE_FLAG)
        } else if only_mutations {
            Some(ONLY_MUTATIONS_FLAG)
        } else if min_severity.is_some() {
            Some(MIN_SEVERITY_FLAG)
        } else if max_depth.is_some() {
            Some(MAX_DEPTH_FLAG)
        } else if max_branches.is_some() {
            Some(MAX_BRANCHES_FLAG)
        } else {
            None
        };
        if let Some(flag) = orphan {
            return Err(Said::about_line(
                &said::BAD_VALUE,
                format!("`{flag}` requires `{FULL_FLAG}`"),
            ));
        }
    }
    let explore = explore_flag.then(|| {
        let mut options = nux_standalone_harness::ExploreOptions::default();
        if let Some(v) = max_depth {
            options.max_depth = v;
        }
        if let Some(v) = max_branches {
            options.max_branches = v;
        }
        if let Some(v) = max_enum_outcomes {
            options.max_enum_outcomes = v;
        }
        options.only_mutations = only_mutations;
        ExploreConfig {
            options,
            strict_explore,
            fail_on_truncated,
            min_severity: min_severity.unwrap_or(nux_standalone_harness::ExploreSeverity::Warning),
        }
    });
    let full = full_flag.then(|| {
        let mut options = nux_standalone_harness::ExploreOptions::default();
        if let Some(v) = max_depth {
            options.max_depth = v;
        }
        if let Some(v) = max_branches {
            options.max_branches = v;
        }
        options.only_mutations = only_mutations;
        crate::report::FullOptions {
            against,
            explore: options,
            min_severity: min_severity.unwrap_or(nux_standalone_harness::ExploreSeverity::Warning),
            fail_on_explore,
        }
    });
    let Some(folder) = folder else {
        return Err(Said::about_line(&said::NO_FOLDER, "no folder is named".to_string()));
    };
    Ok(Asked { folder, json, root, filter, libs, platform, strict_media, advisories, explore, full })
}

/// Whether an argument is written as a flag: it starts with `-` and is
/// more than `-`.
pub(crate) fn is_flag(arg: &OsString) -> bool {
    let text = arg.to_string_lossy();
    text.starts_with('-') && text.len() > 1
}

pub(crate) fn twice(flag: &str) -> Said {
    Said::about_line(&said::FLAG_TWICE, format!("`{flag}` is given twice"))
}

/// A file found under the folder: its path inside it, part by part.
type Found = Vec<OsString>;

/// What [`load`] reads of a folder: its `.pr` files, each as its path
/// inside the folder and its text, in the order of the paths; and every
/// other file, each as its path, its kind and its size in bytes
/// ([`listed`]), in the order of the paths.
pub(crate) struct Loaded {
    pub(crate) files: Vec<(String, String)>,
    pub(crate) assets: Vec<(String, AssetKind, u64)>,
}

/// The files under `folder` ([`Loaded`]); or what the command refuses
/// about the folder and what is under it, every such path in that order.
pub(crate) fn load(folder: &Path) -> Result<Loaded, Vec<Said>> {
    load_excluding(folder, &[])
}

/// Validates that `folder` exists and is a readable directory before reading
/// optional files inside it (such as `nux.toml`), so passing a regular file
/// reports `command.not_folder` rather than `ENOTDIR` (`command.unreadable`).
pub(crate) fn ensure_folder(folder: &Path) -> Result<(), Said> {
    let shown = lossy(folder.as_os_str());
    match fs::metadata(folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err(Said::about(&said::NOT_FOUND, shown.clone(), format!("nothing is at `{shown}`")))
        }
        Err(error) => Err(unreadable(shown, &error.to_string())),
        Ok(metadata) if !metadata.is_dir() => {
            Err(Said::about(&said::NOT_FOLDER, shown.clone(), format!("`{shown}` is a file, not a folder")))
        }
        Ok(_) => Ok(()),
    }
}

/// Like [`load`], skipping any subdirectory whose canonical path appears in
/// `excluded_dirs` (used so vendored external libraries inside the Experience
/// folder are loaded strictly as external library modules, not local files).
pub(crate) fn load_excluding(folder: &Path, excluded_dirs: &[PathBuf]) -> Result<Loaded, Vec<Said>> {
    load_excluding_dirs(folder, excluded_dirs, &[], false)
}

/// Like [`load_excluding`], additionally skipping any subdirectory whose name
/// appears in `skip_dir_names` (or starts with `bazel-` when `skip_bazel_prefix`
/// is true).
pub(crate) fn load_excluding_dirs(
    folder: &Path,
    excluded_dirs: &[PathBuf],
    skip_dir_names: &[&str],
    skip_bazel_prefix: bool,
) -> Result<Loaded, Vec<Said>> {
    ensure_folder(folder).map_err(|said| vec![said])?;
    let shown = lossy(folder.as_os_str());
    let mut found = Vec::new();
    let mut others = Vec::new();
    let mut refused = Vec::new();
    walk(
        folder,
        &mut Vec::new(),
        excluded_dirs,
        skip_dir_names,
        skip_bazel_prefix,
        &mut found,
        &mut others,
        &mut refused,
    );
    let mut files = Vec::new();
    for parts in found {
        match read(folder, &parts) {
            Ok(file) => files.push(file),
            Err(said) => refused.push(said),
        }
    }
    if !refused.is_empty() {
        refused.sort_by(|a, b| a.path().cmp(b.path()));
        return Err(refused);
    }
    if !files.iter().any(|(path, _)| path.ends_with(SOURCE)) {
        return Err(vec![Said::about(&said::NO_FILES, shown.clone(), format!("no `.pr` file is in `{shown}` or the folders under it"))]);
    }
    files.sort();
    let mut assets: Vec<(String, AssetKind, u64)> = others.iter().filter_map(|parts| listed(folder, parts)).collect();
    assets.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(Loaded { files, assets })
}

/// Finds every file in the folder at `inside` under `folder`, and in the
/// folders under it: each `.pr` file in `found`, and every other file in
/// `others`. A symbolic link is passed over; a folder or a `.pr` file
/// that cannot be read, or a `.pr` that is not a file, is refused.
fn walk(
    folder: &Path,
    inside: &mut Found,
    excluded_dirs: &[PathBuf],
    skip_dir_names: &[&str],
    skip_bazel_prefix: bool,
    found: &mut Vec<Found>,
    others: &mut Vec<Found>,
    refused: &mut Vec<Said>,
) {
    let at: PathBuf = inside.iter().fold(folder.to_path_buf(), |path, part| path.join(part));
    if !inside.is_empty()
        && !excluded_dirs.is_empty()
        && fs::canonicalize(&at).is_ok_and(|canon| excluded_dirs.iter().any(|ex| ex == &canon))
    {
        return;
    }
    let entries = match fs::read_dir(&at) {
        Ok(entries) => entries,
        Err(error) => {
            refused.push(unreadable(named(folder, inside), &error.to_string()));
            return;
        }
    };
    let mut entries: Vec<_> = match entries.collect::<Result<Vec<_>, _>>() {
        Ok(entries) => entries,
        Err(error) => {
            refused.push(unreadable(named(folder, inside), &error.to_string()));
            return;
        }
    };
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        inside.push(entry.file_name());
        match entry.file_type() {
            Err(error) => refused.push(unreadable(joined(inside), &error.to_string())),
            Ok(kind) if kind.is_symlink() => {}
            Ok(kind) if kind.is_dir() => {
                let dir_name = lossy(&entry.file_name());
                let skipped = skip_dir_names.contains(&dir_name.as_str())
                    || (skip_bazel_prefix && dir_name.starts_with("bazel-"));
                if !skipped {
                    walk(
                        folder,
                        inside,
                        excluded_dirs,
                        skip_dir_names,
                        skip_bazel_prefix,
                        found,
                        others,
                        refused,
                    );
                }
            }
            Ok(kind) if is_source(&entry.file_name()) => {
                if kind.is_file() {
                    found.push(inside.clone());
                } else {
                    refused.push(unreadable(joined(inside), "it is not a file"));
                }
            }
            Ok(kind) if kind.is_file() => others.push(inside.clone()),
            Ok(_) => {}
        }
        inside.pop();
    }
}

/// A file found under the folder that is not a `.pr` file, as the
/// compiler takes it: its path inside the folder, its parts joined by `/`;
/// its kind ([`asset_kind`]), from its name and, for a picture, its first
/// [`HEADER_BYTES`], read only when its kind is told from them
/// ([`reads_header`]); and its size in bytes. A file whose path is not
/// UTF-8 is not listed: no program can name it. A picture whose header
/// cannot be read is handed in with no header, and so is listed as
/// another kind of file, as the phone's import would not take it.
fn listed(folder: &Path, parts: &Found) -> Option<(String, AssetKind, u64)> {
    let path: Option<Vec<&str>> = parts.iter().map(|part| part.to_str()).collect();
    let path = path?.join("/");
    let on_disk = parts.iter().fold(folder.to_path_buf(), |path, part| path.join(part));
    let bytes = fs::metadata(&on_disk).map_or(0, |metadata| metadata.len());
    let mut header = Vec::new();
    let mut kind = AssetKind::Other;
    if reads_header(&path) {
        if let Ok(mut file) = fs::File::open(&on_disk) {
            if std::io::Read::read_to_end(&mut std::io::Read::take(&mut file, HEADER_BYTES), &mut header).is_ok() {
                kind = asset_kind(&path, &header);
                if kind == AssetKind::Other {
                    if let Some(offset) = video_tail_offset(&path, &header) {
                        if offset < bytes && std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(offset)).is_ok() {
                            let mut tail = Vec::new();
                            if std::io::Read::read_to_end(&mut std::io::Read::take(&mut file, HEADER_BYTES), &mut tail).is_ok() {
                                kind = asset_kind_from_offset(&path, &tail);
                            }
                        }
                    }
                }
            }
        }
    } else {
        kind = asset_kind(&path, &[]);
    }
    Some((path, kind, bytes))
}

/// Whether a name ends `.pr`, `.luau`, or `.wgsl`.
fn is_source(name: &std::ffi::OsStr) -> bool {
    let bytes = name.as_encoded_bytes();
    bytes.ends_with(SOURCE.as_bytes())
        || bytes.ends_with(SCRIPT.as_bytes())
        || bytes.ends_with(SHADER.as_bytes())
}

/// A file found, as the compiler takes it: its path inside the folder,
/// its parts joined by `/`, and its text.
fn read(folder: &Path, parts: &Found) -> Result<(String, String), Said> {
    let shown = joined(parts);
    let path: Option<Vec<&str>> = parts.iter().map(|part| part.to_str()).collect();
    let Some(path) = path else {
        return Err(Said::about(&said::NOT_TEXT, shown, "its path is not UTF-8".to_string()));
    };
    let on_disk = parts.iter().fold(folder.to_path_buf(), |path, part| path.join(part));
    let bytes = fs::read(on_disk).map_err(|error| unreadable(shown.clone(), &error.to_string()))?;
    let text = String::from_utf8(bytes).map_err(|_| Said::about(&said::NOT_TEXT, shown.clone(), format!("`{shown}` is not UTF-8 text")))?;
    Ok((path.join("/"), text))
}

/// A path inside the folder, its parts joined by `/`, any part that is
/// not UTF-8 shown with replacement characters.
fn joined(parts: &[OsString]) -> String {
    parts.iter().map(|part| lossy(part)).collect::<Vec<_>>().join("/")
}

/// A folder found under the folder by its path inside it, or the folder
/// itself as it was named.
fn named(folder: &Path, inside: &[OsString]) -> String {
    if inside.is_empty() { lossy(folder.as_os_str()) } else { joined(inside) }
}

pub(crate) fn unreadable(path: String, why: &str) -> Said {
    let message = format!("`{path}` cannot be read: {why}");
    Said::about(&said::UNREADABLE, path, message)
}

/// What `nux check` says of a program that compiles with a warning, built
/// by hand, as no kind of warning is in the compiler's table yet: the
/// warning in both forms, the count line, and that it passes.
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use primer_compile::refusals::{Edit, Place};
    use primer_compile::syntax::{Pos, Span};
    use primer_compile::warnings::Warning;

    use super::*;

    const MAIN: &str = "component App\n  state plan = \"monthly\"\n";

    fn span(line: u32, column: u32, end: u32) -> Span {
        Span::new(Pos::new(line, column), Pos::new(line, end))
    }

    fn warning() -> Warning {
        Warning {
            id: "example.made_up",
            file: "main".to_string(),
            at: span(2, 9, 13),
            message: "`plan` is not saved.".to_string(),
            write: Some(Edit { at: span(2, 25, 25), text: "  persist".to_string() }),
            fix: "Write `persist` last on `state plan`.".to_string(),
            also: vec![Place { file: "main".to_string(), at: span(1, 11, 14), note: "`App` holds it".to_string() }],
        }
    }

    fn checked(warnings: Warnings) -> Checked {
        let saves = Tested { name: "saves".to_string(), kind: "component", file: "main.test.pr".to_string(), failure: None, needs_screen: Vec::new(), properties: Vec::new() };
        Checked {
            files: vec![("main.pr".to_string(), MAIN.to_string())],
            library_files: Vec::new(),
            outcome: Outcome::Tested(
                vec![saves],
                warnings,
                Vec::new(),
                tested::ReportOptions { filter: None, total_tests: 1, list_tests: false, ..tested::ReportOptions::default() },
            ),
        }
    }

    #[test]
    fn a_warning_is_printed_and_fails_nothing() {
        let checked = checked(Warnings { warnings: vec![warning()], more: 0 });
        assert!(checked.passed());
        let (text, code) = said_of(&checked, false);
        assert_eq!(code, CLEAN);
        assert_eq!(
            text,
            "\
main.pr:2:9 warning example.made_up
  2 |   state plan = \"monthly\"
    |         ^^^^
  `plan` is not saved.
  write: state plan = \"monthly\"  persist
  fix: Write `persist` last on `state plan`.
  main.pr:1:11 `App` holds it

1 file read; the program compiles, and its 1 test passes. 1 warning, which fails nothing: read it above.
"
        );
        let (json, code) = said_of(&checked, true);
        assert_eq!(code, CLEAN);
        assert_eq!(
            json,
            "{\"stage\":\"written\",\"ran_out\":false,\"more\":0,\"refusals\":[],\"faults\":[],\"warnings\":[{\"id\":\"example.made_up\",\"file\":\"main\",\"start\":{\"line\":2,\"column\":9},\"end\":{\"line\":2,\"column\":13},\"message\":\"`plan` is not saved.\",\"write\":{\"start\":{\"line\":2,\"column\":25},\"end\":{\"line\":2,\"column\":25},\"text\":\"  persist\"},\"fix\":\"Write `persist` last on `state plan`.\",\"also\":[{\"file\":\"main\",\"start\":{\"line\":1,\"column\":11},\"end\":{\"line\":1,\"column\":14},\"note\":\"`App` holds it\"}],\"rule\":null}],\"more_warnings\":0,\"tests\":[{\"name\":\"saves\",\"kind\":\"component\",\"failure\":null}]}\n"
        );
    }

    /// The count line says how many were found: several, and past the
    /// cap, how many of them are shown.
    #[test]
    fn the_count_line_counts_every_warning_found() {
        let count = |listed: usize, more: usize| {
            let (text, _) = said_of(&checked(Warnings { warnings: vec![warning(); listed], more }), false);
            text.lines().last().unwrap().to_string()
        };
        assert_eq!(count(2, 0), "1 file read; the program compiles, and its 1 test passes. 2 warnings, which fail nothing: read them above.");
        assert_eq!(count(20, 5), "1 file read; the program compiles, and its 1 test passes. 25 warnings, 20 shown above. They fail nothing.");
    }

    /// With no warning, the text form is the count line alone, as it was
    /// before there were warnings, and the JSON form lists none.
    #[test]
    fn with_no_warning_the_text_is_the_count_alone() {
        let checked = checked(Warnings::default());
        assert_eq!(said_of(&checked, false), ("1 file read; the program compiles, and its 1 test passes.\n".to_string(), CLEAN));
        assert!(said_of(&checked, true).0.contains(",\"faults\":[],\"warnings\":[],\"more_warnings\":0,\"tests\":["));
    }

    #[test]
    fn glb_extension_verification_matches_magic_bytes() {
        assert!(bytes_match_media_extension(".nuxie/media/abc.glb", b"glTF\x02\x00\x00\x00"));
        assert!(!bytes_match_media_extension(".nuxie/media/abc.glb", b"\x89PNG\r\n\x1a\n"));
        assert!(!bytes_match_media_extension(".nuxie/media/abc.png", b"glTF\x02\x00\x00\x00"));
    }

    #[test]
    fn check_accepts_model3d_standin_and_strict_media_flags_it() {
        let dir = std::env::temp_dir().join(format!("nux-cli-model3d-media-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let media = r#"use model3d, Model3D from "nuxie/media"

source compass(): Model3D  needs server
  let mesh = model3d(model="tripo3d/h3.1/text-to-3d", prompt="brass compass")
  mesh
"#;
        let main = r#"use compass from "media"
use model3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  resource hero = compass()

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Page(model=hero.address)

component Page
  props
    model: string

  view
    model3d model width=240 height=240
"#;
        fs::write(dir.join("media.pr"), media).unwrap();
        fs::write(dir.join("main.pr"), main).unwrap();

        let mut out = Vec::new();
        let code = run(&[dir.as_os_str().to_os_string()], &mut out);
        let text = String::from_utf8(out).unwrap();
        assert_eq!(code, CLEAN, "stand-in model3d must pass nux check:\n{text}");

        let mut strict_out = Vec::new();
        let strict_code = run(
            &[dir.as_os_str().to_os_string(), OsString::from("--strict-media")],
            &mut strict_out,
        );
        let strict_text = String::from_utf8(strict_out).unwrap();
        assert_ne!(strict_code, CLEAN, "unresolved model3d must fail --strict-media");
        assert!(strict_text.contains("model3d"), "strict-media report should name model3d:\n{strict_text}");

        let mut json_out = Vec::new();
        let json_code = run(
            &[dir.as_os_str().to_os_string(), OsString::from("--json")],
            &mut json_out,
        );
        let json_text = String::from_utf8(json_out).unwrap();
        assert_eq!(json_code, CLEAN, "stand-in model3d --json must pass:\n{json_text}");
        let parsed: serde_json::Value = serde_json::from_str(&json_text).unwrap();
        let steps = parsed["media_steps"].as_array().expect("model3d media_steps array");
        assert_eq!(steps.len(), 1, "{json_text}");
        assert_eq!(steps[0]["key"].as_str(), Some("hero/mesh"));
        assert_eq!(steps[0]["resource"].as_str(), Some("hero"));
        assert_eq!(steps[0]["step"].as_str(), Some("mesh"));
        assert_eq!(steps[0]["kind"].as_str(), Some("model3d"));
        assert_eq!(steps[0]["file"].as_str(), Some("media.pr"));
        assert_eq!(steps[0]["line"].as_u64(), Some(4));
        assert_eq!(steps[0]["model"].as_str(), Some("tripo3d/h3.1/text-to-3d"));
        assert_eq!(steps[0]["prompt"].as_str(), Some("brass compass"));
        assert!(steps[0]["chosen"].is_null());
        assert_eq!(steps[0]["address"].as_str(), Some("media/hero/mesh.glb"));
        assert!(steps[0]["poster"].is_null());
        assert_eq!(steps[0]["width"].as_u64(), Some(0));
        assert_eq!(steps[0]["height"].as_u64(), Some(0));
        assert_eq!(steps[0]["bytes"].as_u64(), Some(0));
        assert_eq!(steps[0]["seconds"].as_f64(), Some(0.0));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_still_validates_user_supplied_glb_under_media_prefix() {
        let dir = std::env::temp_dir().join(format!("nux-cli-media-prefix-glb-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("media")).unwrap();
        // Structurally valid GLB header with invalid glTF JSON so asset_kind accepts it as Model3d
        // but validate_model3d_assets rejects it during full glTF parsing.
        let bad_json = b"{\"asset\":{\"version\":\"2.0\"},\"scenes\":[{\"nodes\":[999]}]}   ";
        let mut corrupt_glb = Vec::new();
        corrupt_glb.extend_from_slice(b"glTF");
        corrupt_glb.extend_from_slice(&2u32.to_le_bytes());
        corrupt_glb.extend_from_slice(&(20u32 + bad_json.len() as u32).to_le_bytes());
        corrupt_glb.extend_from_slice(&(bad_json.len() as u32).to_le_bytes());
        corrupt_glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        corrupt_glb.extend_from_slice(bad_json);
        fs::write(dir.join("media/car.glb"), &corrupt_glb).unwrap();
        let main = r#"use model3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Page()

component Page
  view
    model3d "media/car.glb" width=240 height=240
"#;
        fs::write(dir.join("main.pr"), main).unwrap();

        let mut out = Vec::new();
        let code = run(&[dir.as_os_str().to_os_string()], &mut out);
        let text = String::from_utf8(out).unwrap();
        assert_ne!(code, CLEAN, "corrupt user-supplied media/car.glb must not bypass validation:\n{text}");
        assert!(text.contains("media/car.glb"), "expected error for media/car.glb:\n{text}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_accepts_ext_texture_webp_glb_and_rejects_malformed_webp_glb() {
        const VALID_2X1_WEBP: &[u8] = &[
            0x52, 0x49, 0x46, 0x46, 0x22, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50,
            0x38, 0x4c, 0x15, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x00, 0x00, 0x10, 0x0f, 0x70, 0x04,
            0xbc, 0x43, 0xc2, 0x9f, 0x67, 0xb8, 0x80, 0x31, 0xa2, 0x02, 0x11, 0xfd, 0x0f, 0x00,
        ];
        let build_webp_glb = |webp_bytes: &[u8], with_mime: bool| -> Vec<u8> {
            let mut bin = Vec::new();
            for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            let img_offset = bin.len();
            bin.extend_from_slice(webp_bytes);
            while bin.len() % 4 != 0 {
                bin.push(0);
            }
            let image_entry = if with_mime {
                r#"{"bufferView":1,"mimeType":"image/webp"}"#
            } else {
                r#"{"bufferView":1}"#
            };
            let json_str = format!(
                r#"{{"asset":{{"version":"2.0"}},"extensionsUsed":["EXT_texture_webp"],"extensionsRequired":["EXT_texture_webp"],"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":{img_offset},"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],"images":[{image_entry}],"textures":[{{"extensions":{{"EXT_texture_webp":{{"source":0}}}}}}],"materials":[{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}}}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
                bin.len(),
                webp_bytes.len()
            );
            let mut json = json_str.into_bytes();
            while json.len() % 4 != 0 {
                json.push(b' ');
            }
            let total = 12 + 8 + json.len() + 8 + bin.len();
            let mut glb = Vec::with_capacity(total);
            glb.extend_from_slice(b"glTF");
            glb.extend_from_slice(&2u32.to_le_bytes());
            glb.extend_from_slice(&(total as u32).to_le_bytes());
            glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
            glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
            glb.extend_from_slice(&json);
            glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
            glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
            glb.extend_from_slice(&bin);
            glb
        };

        let dir = std::env::temp_dir().join(format!("nux-cli-webp-glb-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("assets")).unwrap();
        let main = r#"use model3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Page()

component Page
  view
    model3d "assets/hero.glb" width=240 height=240
"#;
        fs::write(dir.join("main.pr"), main).unwrap();

        // 1. Valid `EXT_texture_webp` GLB with explicit `image/webp` MIME passes `nux check`.
        fs::write(dir.join("assets/hero.glb"), build_webp_glb(VALID_2X1_WEBP, true)).unwrap();
        let mut out = Vec::new();
        let code = run(&[dir.as_os_str().to_os_string()], &mut out);
        let text = String::from_utf8(out).unwrap();
        assert_eq!(code, CLEAN, "valid EXT_texture_webp GLB must pass nux check:\n{text}");

        // 2. Valid `EXT_texture_webp` GLB with omitted MIME type (magic bytes) also passes `nux check`.
        fs::write(dir.join("assets/hero.glb"), build_webp_glb(VALID_2X1_WEBP, false)).unwrap();
        let mut out_no_mime = Vec::new();
        let code_no_mime = run(&[dir.as_os_str().to_os_string()], &mut out_no_mime);
        let text_no_mime = String::from_utf8(out_no_mime).unwrap();
        assert_eq!(
            code_no_mime, CLEAN,
            "valid EXT_texture_webp GLB without mimeType must pass nux check:\n{text_no_mime}"
        );

        // 3. Malformed WebP payload inside GLB fails `nux check` cleanly.
        fs::write(dir.join("assets/hero.glb"), build_webp_glb(b"RIFF\x04\x00\x00\x00WEBP", true)).unwrap();
        let mut out_bad = Vec::new();
        let code_bad = run(&[dir.as_os_str().to_os_string()], &mut out_bad);
        let text_bad = String::from_utf8(out_bad).unwrap();
        assert_ne!(code_bad, CLEAN, "malformed WebP GLB must fail nux check:\n{text_bad}");
        assert!(text_bad.contains("assets/hero.glb"), "expected error for assets/hero.glb:\n{text_bad}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn audio_extension_verification_and_strict_media_lock_resolution_work_end_to_end() {
        // 1. Magic-byte extension checks across ID3 MP3, raw MPEG-1/2 sync MP3, WAV, M4A, FLAC.
        assert!(bytes_match_media_extension(".nuxie/media/a.mp3", b"ID3\x03\x00\x00\x00"));
        assert!(bytes_match_media_extension(".nuxie/media/a.mp3", &[0xFF, 0xFB, 0x90, 0x00]));
        assert!(bytes_match_media_extension(".nuxie/media/a.mp3", &[0xFF, 0xFA, 0x90, 0x00]));
        assert!(bytes_match_media_extension(".nuxie/media/a.mp3", &[0xFF, 0xF3, 0x48, 0x00]));
        assert!(bytes_match_media_extension(".nuxie/media/a.mp3", &[0xFF, 0xF2, 0x48, 0x00]));
        assert!(!bytes_match_media_extension(".nuxie/media/a.mp3", b"\x89PNG\r\n\x1a\n"));
        assert!(!bytes_match_media_extension(".nuxie/media/a.mp3", &[0xFF, 0xF1, 0x50, 0x80]));
        assert!(bytes_match_media_extension(".nuxie/media/a.wav", b"RIFF\x24\x00\x00\x00WAVEfmt "));
        assert!(bytes_match_media_extension(".nuxie/media/a.m4a", b"\x00\x00\x00\x18ftypM4A "));
        assert!(bytes_match_media_extension(".nuxie/media/a.flac", b"fLaC\x00\x00\x00\x22"));

        let dir = std::env::temp_dir().join(format!("nux-cli-audio-media-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".nuxie/media")).unwrap();
        let media = r#"use audio, Audio from "nuxie/media"

shape SfxSettings
  duration_seconds: number
  loop: boolean

source sfx(prompt: string, seconds: number, loop: boolean): Audio  needs server
  let clip = audio(
    model="elevenlabs/sound-effects/v3",
    prompt=prompt,
    settings=SfxSettings(duration_seconds=seconds, loop=loop)
  )
  clip
"#;
        let main = r#"use sfx from "media"
use play_audio, stop_audio from "nux/audio"

routes nav
  home "/"

event client opened()

component App
  resource crack = sfx(prompt="crisp wax seal crack", seconds=0.8, loop=false)

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action break_seal
    play_audio(src=crack.address, volume=0.9, pitch=1.0)

  action hush
    stop_audio()

  view
    for e in stack(nav) key=e.id
      Page(break_seal=break_seal, hush=hush)

component Page
  props
    break_seal: action
    hush: action

  view
    column
      button id="crack" press=break_seal
        text "Crack"
      button id="hush" press=hush
        text "Hush"
"#;
        let test_pr = r#"test "tapping crack plays generated audio and hush stops all"
  event opened
  expect route home
  tap "crack"
  expect sent play_audio src="media/crack/clip.mp3" volume=0.9
  tap "hush"
  expect sent stop_audio
"#;
        fs::write(dir.join("media.pr"), media).unwrap();
        fs::write(dir.join("main.pr"), main).unwrap();
        fs::write(dir.join("main.test.pr"), test_pr).unwrap();

        // 2. Stand-in passes plain `nux check` (including `.test.pr`!) and fails `--strict-media`.
        let mut out = Vec::new();
        let code = run(&[dir.as_os_str().to_os_string(), OsString::from("--json")], &mut out);
        let json_text = String::from_utf8(out).unwrap();
        assert_eq!(code, CLEAN, "stand-in audio must pass nux check:\n{json_text}");
        let parsed: serde_json::Value = serde_json::from_str(&json_text).unwrap();
        let recipe = parsed["media_steps"][0]["recipe"].as_str().unwrap().to_owned();
        assert_eq!(parsed["media_steps"][0]["kind"], "audio");

        let mut strict_out = Vec::new();
        let strict_code = run(
            &[dir.as_os_str().to_os_string(), OsString::from("--strict-media")],
            &mut strict_out,
        );
        let strict_text = String::from_utf8(strict_out).unwrap();
        assert_ne!(strict_code, CLEAN, "unresolved audio must fail --strict-media");
        assert!(strict_text.contains("audio"), "strict-media report should name audio:\n{strict_text}");

        // 3. Resolve via `media.lock` with raw-sync MP3 bytes + `durationMs: 850` -> passes `--strict-media`!
        let mp3_bytes = [0xFFu8, 0xFB, 0x90, 0x00, 0x11, 0x22, 0x33, 0x44];
        let hash = sha256_hex(&mp3_bytes);
        let blob_rel = media_asset_path(&hash, "audio/mpeg");
        assert!(blob_rel.ends_with(".mp3"));
        fs::write(dir.join(&blob_rel), mp3_bytes).unwrap();
        let lock_json = format!(
            "{{\"schema\":\"nuxie.media-lock.v1\",\"entries\":{{\"{recipe}\":{{\"chosen\":\"sha256:{hash}\",\"contentType\":\"audio/mpeg\",\"durationMs\":850}}}}}}"
        );
        fs::write(dir.join(MEDIA_LOCK_PATH), lock_json).unwrap();

        let mut resolved_out = Vec::new();
        let resolved_code = run(
            &[
                dir.as_os_str().to_os_string(),
                OsString::from("--strict-media"),
                OsString::from("--json"),
            ],
            &mut resolved_out,
        );
        let resolved_text = String::from_utf8(resolved_out).unwrap();
        assert_eq!(resolved_code, CLEAN, "resolved audio must pass --strict-media:\n{resolved_text}");
        let resolved_json: serde_json::Value = serde_json::from_str(&resolved_text).unwrap();
        assert_eq!(resolved_json["media_steps"][0]["address"], blob_rel);
        assert_eq!(resolved_json["media_steps"][0]["seconds"], 0.85);
        assert_eq!(resolved_json["missing_media"], serde_json::json!([]));
        assert_eq!(resolved_json["unused_media_resources"], serde_json::json!([]));

        // 4. Adding an unused audio resource fails `--strict-media` cleanly.
        let unused_main = main.replace(
            "  resource crack = sfx(prompt=\"crisp wax seal crack\", seconds=0.8, loop=false)",
            "  resource crack = sfx(prompt=\"crisp wax seal crack\", seconds=0.8, loop=false)\n  resource unused_sfx = sfx(prompt=\"never wired\", seconds=0.4, loop=false)",
        );
        fs::write(dir.join("main.pr"), unused_main).unwrap();
        let mut unused_out = Vec::new();
        let unused_code = run(
            &[
                dir.as_os_str().to_os_string(),
                OsString::from("--strict-media"),
                OsString::from("--json"),
            ],
            &mut unused_out,
        );
        let unused_text = String::from_utf8(unused_out).unwrap();
        assert_ne!(unused_code, CLEAN, "unused audio resource must fail --strict-media");
        let unused_json: serde_json::Value = serde_json::from_str(&unused_text).unwrap();
        assert_eq!(unused_json["unused_media_resources"][0]["key"], "unused_sfx/clip");
        assert_eq!(unused_json["unused_media_resources"][0]["kind"], "audio");

        let _ = fs::remove_dir_all(&dir);
    }

    fn synthetic_test_glb(triangles: usize, min_bin_bytes: usize, node_name: &str) -> Vec<u8> {
        assert!(triangles >= 1);
        let idx_count = triangles.saturating_mul(3);
        let mut bin = Vec::with_capacity(
            36usize.saturating_add(idx_count).max(min_bin_bytes).saturating_add(4),
        );
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        let idx_offset = bin.len();
        for _ in 0..triangles {
            bin.extend_from_slice(&[0u8, 1u8, 2u8]);
        }
        if bin.len() < min_bin_bytes {
            bin.resize(min_bin_bytes, 0);
        }
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let json_str = format!(
            r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":{idx_offset},"byteLength":{idx_count}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}},{{"bufferView":1,"componentType":5121,"count":{idx_count},"type":"SCALAR"}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],"nodes":[{{"name":"{node_name}","mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
            bin.len()
        );
        let mut json = json_str.into_bytes();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let total = 28usize
            .saturating_add(json.len())
            .saturating_add(bin.len());
        let mut glb = Vec::with_capacity(total);
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);
        glb
    }

    #[test]
    fn check_emits_non_blocking_glb_budget_warnings_across_single_multi_size_and_media_lock() {
        let base = std::env::temp_dir().join(format!(
            "nux-cli-glb-budget-check-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);

        // 1. Clean GLB (<= 40K tris, <= 10 MiB) produces 0 warnings.
        let clean_dir = base.join("clean");
        fs::create_dir_all(clean_dir.join("assets")).unwrap();
        fs::write(
            clean_dir.join("assets/hero.glb"),
            synthetic_test_glb(40_000, 0, "CleanHero"),
        )
        .unwrap();
        fs::write(
            clean_dir.join("main.pr"),
            r#"use model3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page()

component Page
  view
    model3d "assets/hero.glb" width=240 height=240
"#,
        )
        .unwrap();
        let mut clean_json_out = Vec::new();
        let clean_code = run(
            &[clean_dir.as_os_str().to_os_string(), OsString::from("--json")],
            &mut clean_json_out,
        );
        let clean_json_str = String::from_utf8(clean_json_out).unwrap();
        assert_eq!(clean_code, CLEAN, "{clean_json_str}");
        let clean_json: serde_json::Value = serde_json::from_str(&clean_json_str).unwrap();
        assert_eq!(clean_json["warnings"].as_array().unwrap().len(), 0, "{clean_json_str}");

        // 2. Single GLB > 40K tris emits hero warning in JSON & text while exiting CLEAN (0).
        fs::write(
            clean_dir.join("assets/hero.glb"),
            synthetic_test_glb(45_000, 0, "HeavyHero"),
        )
        .unwrap();
        let mut hero_json_out = Vec::new();
        let hero_code = run(
            &[clean_dir.as_os_str().to_os_string(), OsString::from("--json")],
            &mut hero_json_out,
        );
        let hero_json_str = String::from_utf8(hero_json_out).unwrap();
        assert_eq!(hero_code, CLEAN, "hero budget warning must not fail check:\n{hero_json_str}");
        let hero_json: serde_json::Value = serde_json::from_str(&hero_json_str).unwrap();
        let hero_warnings = hero_json["warnings"].as_array().unwrap();
        assert_eq!(hero_warnings.len(), 1, "{hero_json_str}");
        assert_eq!(hero_warnings[0]["id"], "model3d.glb_triangles");
        assert_eq!(hero_warnings[0]["file"], "assets/hero.glb");
        assert!(hero_warnings[0]["message"].as_str().unwrap().contains("45,000"));

        let mut hero_text_out = Vec::new();
        let hero_text_code = run(&[clean_dir.as_os_str().to_os_string()], &mut hero_text_out);
        let hero_text = String::from_utf8(hero_text_out).unwrap();
        assert_eq!(hero_text_code, CLEAN, "{hero_text}");
        assert!(hero_text.contains("assets/hero.glb:1:1 warning model3d.glb_triangles"), "{hero_text}");
        assert!(hero_text.contains("1 warning, which fails nothing"), "{hero_text}");

        // 3. Oversized > 10 MiB GLB (1 triangle) triggers file-size advisory cleanly.
        fs::write(
            clean_dir.join("assets/hero.glb"),
            synthetic_test_glb(1, 10 * 1024 * 1024 + 4096, "BigFile"),
        )
        .unwrap();
        let mut size_out = Vec::new();
        let size_code = run(
            &[clean_dir.as_os_str().to_os_string(), OsString::from("--json")],
            &mut size_out,
        );
        let size_str = String::from_utf8(size_out).unwrap();
        assert_eq!(size_code, CLEAN, "file-size advisory must not fail check:\n{size_str}");
        let size_json: serde_json::Value = serde_json::from_str(&size_str).unwrap();
        let size_warnings = size_json["warnings"].as_array().unwrap();
        assert_eq!(size_warnings.len(), 1, "{size_str}");
        assert_eq!(size_warnings[0]["id"], "model3d.glb_size");
        assert_eq!(size_warnings[0]["file"], "assets/hero.glb");

        // 4. Three distinct 30K-tri GLBs (90K total) -> 0 hero warnings, 1 scene-total advisory
        //    listing contributors; repeated reference to `a.glb` is deduplicated cleanly.
        let multi_dir = base.join("multi");
        fs::create_dir_all(multi_dir.join("models")).unwrap();
        fs::write(
            multi_dir.join("models/alpha.glb"),
            synthetic_test_glb(35_000, 0, "Alpha"),
        )
        .unwrap();
        fs::write(
            multi_dir.join("models/beta.glb"),
            synthetic_test_glb(30_000, 0, "Beta"),
        )
        .unwrap();
        fs::write(
            multi_dir.join("models/gamma.glb"),
            synthetic_test_glb(25_000, 0, "Gamma"),
        )
        .unwrap();
        fs::write(
            multi_dir.join("main.pr"),
            r#"use model3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page()

component Page
  view
    column
      model3d "models/alpha.glb" width=120 height=120
      model3d "models/alpha.glb" width=120 height=120
      model3d "models/beta.glb" width=120 height=120
      model3d "models/gamma.glb" width=120 height=120
"#,
        )
        .unwrap();
        let mut multi_out = Vec::new();
        let multi_code = run(
            &[multi_dir.as_os_str().to_os_string(), OsString::from("--json")],
            &mut multi_out,
        );
        let multi_str = String::from_utf8(multi_out).unwrap();
        assert_eq!(multi_code, CLEAN, "scene-total advisory must not fail check:\n{multi_str}");
        let multi_json: serde_json::Value = serde_json::from_str(&multi_str).unwrap();
        let multi_warnings = multi_json["warnings"].as_array().unwrap();
        assert_eq!(multi_warnings.len(), 1, "{multi_str}");
        assert_eq!(multi_warnings[0]["id"], "model3d.scene_triangles");
        assert_eq!(multi_warnings[0]["file"], "main");
        let msg = multi_warnings[0]["message"].as_str().unwrap();
        assert!(msg.contains("90,000 triangles across 3 distinct assets"), "{msg}");
        assert!(msg.contains("if shown together"), "{msg}");
        assert!(msg.contains("models/alpha.glb` 35,000"), "{msg}");
        assert!(msg.contains("models/beta.glb` 30,000"), "{msg}");
        assert!(msg.contains("models/gamma.glb` 25,000"), "{msg}");
        assert_eq!(multi_warnings[0]["also"].as_array().unwrap().len(), 3);

        // 5. `media.lock`-resolved GLB > 40K tris (with a passing `.test.pr` triggering the
        //    stand-in test recompile) still emits the advisory with `media.pr` provenance and exits CLEAN!
        let lock_dir = base.join("media-lock");
        fs::create_dir_all(lock_dir.join(".nuxie/media")).unwrap();
        fs::write(
            lock_dir.join("media.pr"),
            r#"use model3d, Model3D from "nuxie/media"

source compass(): Model3D  needs server
  let mesh = model3d(model="tripo3d/h3.1/text-to-3d", prompt="ornate brass compass")
  mesh
"#,
        )
        .unwrap();
        fs::write(
            lock_dir.join("main.pr"),
            r#"use compass from "media"
use model3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  resource hero = compass()

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Page(model=hero.address)

component Page
  props
    model: string
  view
    model3d model width=240 height=240
"#,
        )
        .unwrap();
        fs::write(
            lock_dir.join("main.test.pr"),
            "test \"opens home\"\n  event opened\n  expect route home\n",
        )
        .unwrap();
        let mut init_out = Vec::new();
        let init_code = run(
            &[lock_dir.as_os_str().to_os_string(), OsString::from("--json")],
            &mut init_out,
        );
        assert_eq!(init_code, CLEAN);
        let init_json: serde_json::Value = serde_json::from_slice(&init_out).unwrap();
        let recipe = init_json["media_steps"][0]["recipe"].as_str().unwrap().to_owned();

        let heavy_glb = synthetic_test_glb(57_000, 0, "OrnateCompass");
        let hash = sha256_hex(&heavy_glb);
        let blob_rel = media_asset_path(&hash, "model/gltf-binary");
        fs::write(lock_dir.join(&blob_rel), &heavy_glb).unwrap();
        let lock_json = format!(
            "{{\"schema\":\"nuxie.media-lock.v1\",\"entries\":{{\"{recipe}\":{{\"chosen\":\"sha256:{hash}\",\"contentType\":\"model/gltf-binary\"}}}}}}"
        );
        fs::write(lock_dir.join(MEDIA_LOCK_PATH), lock_json).unwrap();

        let mut lock_out = Vec::new();
        let lock_code = run(
            &[
                lock_dir.as_os_str().to_os_string(),
                OsString::from("--strict-media"),
                OsString::from("--json"),
            ],
            &mut lock_out,
        );
        let lock_str = String::from_utf8(lock_out).unwrap();
        assert_eq!(lock_code, CLEAN, "media.lock GLB budget warning must stay non-blocking:\n{lock_str}");
        let lock_parsed: serde_json::Value = serde_json::from_str(&lock_str).unwrap();
        let lock_warnings = lock_parsed["warnings"].as_array().unwrap();
        assert_eq!(lock_warnings.len(), 1, "{lock_str}");
        assert_eq!(lock_warnings[0]["id"], "model3d.glb_triangles");
        assert_eq!(lock_warnings[0]["file"], blob_rel);
        assert!(lock_warnings[0]["message"].as_str().unwrap().contains("hero/mesh"), "{lock_str}");
        assert!(lock_warnings[0]["message"].as_str().unwrap().contains("57,000"), "{lock_str}");
        assert_eq!(lock_warnings[0]["also"][0]["file"], "media");
        assert_eq!(lock_warnings[0]["also"][0]["start"]["line"].as_u64(), Some(4));

        // 6. Combined warning cap: 23 unused components + 1 over-budget GLB still respects
        //    the 20-warning cap (`warnings.len() == 20`, `more_warnings == 4`) and surfaces
        //    the GLB budget advisory.
        let cap_dir = base.join("cap");
        fs::create_dir_all(cap_dir.join("assets")).unwrap();
        fs::write(
            cap_dir.join("assets/hero.glb"),
            synthetic_test_glb(45_000, 0, "CappedHero"),
        )
        .unwrap();
        let mut cap_main = String::from(
            r#"use model3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page()

component Page
  view
    model3d "assets/hero.glb" width=240 height=240
"#,
        );
        for idx in 0..23 {
            cap_main.push_str(&format!(
                "\ncomponent Unused{idx}\n  view\n    text \"u{idx}\"\n"
            ));
        }
        fs::write(cap_dir.join("main.pr"), cap_main).unwrap();
        let mut cap_out = Vec::new();
        let cap_code = run(
            &[cap_dir.as_os_str().to_os_string(), OsString::from("--json")],
            &mut cap_out,
        );
        let cap_str = String::from_utf8(cap_out).unwrap();
        assert_eq!(cap_code, CLEAN, "{cap_str}");
        let cap_json: serde_json::Value = serde_json::from_str(&cap_str).unwrap();
        let cap_warnings = cap_json["warnings"].as_array().unwrap();
        assert_eq!(cap_warnings.len(), 20, "{cap_str}");
        assert_eq!(cap_json["more_warnings"].as_u64(), Some(4), "{cap_str}");
        assert!(
            cap_warnings.iter().any(|w| w["id"] == "model3d.glb_triangles"),
            "expected GLB advisory to survive combined 20-warning cap: {cap_str}"
        );

        let _ = fs::remove_dir_all(&base);
    }
}
