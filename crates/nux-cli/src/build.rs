//! `nux build <folder> <out> [--json] [--root <name>] [--experience <id>]`:
//! compiles a folder as `nux check` does and writes what a phone runs it
//! from into `<out>`, made when missing: the plan and each file of the
//! folder its views draw, with the manifest that names them.
//!
//! The folder is read as `nux check` reads it ([`check::load`]) and
//! compiled as every host compiles one ([`primer_folder::compile`]), the plan
//! named as a publish names it ([`primer_folder::header`]) by the
//! Experience's id `--experience` gives, or by the folder's own name, so
//! the bytes are a publish's for the same files and id. A refused program prints as `nux check`
//! prints it, and nothing is written. What is written is what a publish
//! stores ([`primer_folder::publication`]), each file under the name a host
//! gives it here:
//!
//! - `plan.bin`, the plan;
//! - `sha256/<hex>`, each file the views draw, by the SHA-256 of its bytes;
//! - `manifest.json`, which names the plan and each drawn file
//!   by those names ([`primer_folder::Publication::manifest`]).
//!
//! The server program is a publish's to store beside these, and a phone
//! never reads it, so it is not written. Every build writes the same
//! two names and names its drawn files by their bytes, so a folder built
//! into again holds nothing under a name of this build that is not this
//! build's: a `sha256/<hex>` an earlier build left holds the bytes its
//! name says, and the manifest does not name it. This holds when the pool
//! runs the command too, which returns the files a run writes and never
//! removes one. Any other file is left. Its tests are not run, and what
//! the compiler warns about is not printed: `nux check` does both.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use primer_compile::refusals::Refused;
use primer_compile::{Asset, ResolvedMedia, json_string};
use primer_folder::{
    AdmissionBudget, BundleManifestOptions, CompileOptions, Compiled, DrawnKind, Folder,
    CatalogSpec, HostFeatures, MEDIA_ASSET_PREFIX, Publication, ROOT, Role, RstbTargetProfile,
    Stored, WebDomFile, media_asset_hash,
};

use crate::check::{
    self, LIB_FLAG, PLATFORM_FLAG, ROOT_FLAG, STANDALONE_FLAG, STUCK, is_flag,
    load_external_libraries, parse_lib_arg, parse_platform_arg, resolve_cli_platform, twice,
};
use crate::manifest_config::{MAX_BUNDLE_VERSION, ProjectKind, TargetPlatform, load_project_config};
use crate::note::not_written;
use crate::said::{self, Said};
use crate::signing::{
    BUNDLE_ID_FLAG, SIGNED_AT_FLAG, fail_op, fail_verify_error, format_checked_rfc3339_utc,
    format_rfc3339_utc, normalize_whole_second_rfc3339_utc, now_unix_secs, parse_duration_secs,
    source_date_epoch_utc, utc_now_rfc3339,
};
use crate::{CLEAN, JSON, REFUSED, asks_help, json_asked, lossy, usage};

pub(crate) const USAGE: &str = "  nux build <folder> <out> [--json] [--root <name>] [--experience <id>]
            [--lib <pkg>=<dir>]...
            [--standalone | --platform <standalone|nuxie>]
            [--format <bundle|delivery>] [--bundle-id <id>] [--version <n>]
            [--created-at <rfc3339>] [--expires-at <rfc3339> | --expires-in <duration>]
            [--shader-target <all|apple|android|web>]
            [--recordings] [--web-dom] [--archive]
            [--sign-key <path|env:VAR>] [--key-id <id>] [--signed-at <rfc3339>]
      Compiles the folder as nux check does and writes what a device runs
      it from into <out>, made if missing: plan.bin, each file the views
      draw as sha256/<hex>, and manifest.json, which names them.
      With --standalone, --platform standalone, --format bundle, --archive,
      bundle metadata flags, or a standalone nux.toml, enforces the standalone
      compile-time gate and emits the canonical `nux.bundle.v2` manifest (no server bytes).
      With --platform nuxie, --format delivery, or --experience <id>, emits
      `nuxie.nux-publication.v1`.
      With --shader-target, slices compiled RSTB v4 shader payloads to the selected
      backend profile (`all`, `apple`, `android`, or `web`; default `all`).
      With --archive, packs the bundle into a single deterministic `.nux` archive
      file at <out> (mutually exclusive with --format delivery, --experience, and --platform nuxie).
      With --sign-key, signs manifest.json with Ed25519 and writes signature.json
      (`nux.signature.v1`). With --recordings, also writes compiled recordings
      under recordings/ without changing what ships. With --web-dom, writes the
      AOT web DOM bundle under web-dom/ (bound in `webDom.files` for v2 bundles).
      Honors SOURCE_DATE_EPOCH when --created-at or --signed-at are omitted.
      Exits 0 when written, 1 when refused, and 2 when arguments are wrong.
";

/// The flag that names the Experience the plan is named by.
pub(crate) const EXPERIENCE_FLAG: &str = "--experience";
/// Selects manifest schema format (`bundle` = `nux.bundle.v2`, `delivery` = `nuxie.nux-publication.v1`).
pub(crate) const FORMAT_FLAG: &str = "--format";
/// Positive bundle version integer (`1..=9007199254740991`) in `nux.bundle.v2`.
pub(crate) const VERSION_FLAG: &str = "--version";
/// Explicit UTC build timestamp for reproducible `nux.bundle.v2` builds.
pub(crate) const CREATED_AT_FLAG: &str = "--created-at";
/// Explicit expiration timestamp (normalized to canonical UTC whole seconds) in `nux.bundle.v2`.
pub(crate) const EXPIRES_AT_FLAG: &str = "--expires-at";
/// Relative expiration duration from `createdAt` (e.g. `30d`, `24h`) in `nux.bundle.v2`.
pub(crate) const EXPIRES_IN_FLAG: &str = "--expires-in";
/// Opt-in flag slicing compiled RSTB v4 shaders to a single platform target.
pub(crate) const SHADER_TARGET_FLAG: &str = "--shader-target";
/// Opt-in flag writing compiled recordings beside the shipped build under `recordings/`.
pub(crate) const RECORDINGS_FLAG: &str = "--recordings";
/// Opt-in flag writing AOT web DOM bundle beside the shipped build under `web-dom/`.
pub(crate) const WEB_DOM_FLAG: &str = "--web-dom";
/// Opt-in flag writing a single deterministic `.nux` ZIP archive instead of a directory.
pub(crate) const ARCHIVE_FLAG: &str = "--archive";
/// Opt-in flag signing the built manifest.json with Ed25519 (`path` or `env:VAR`).
pub(crate) const SIGN_KEY_FLAG: &str = "--sign-key";
/// Optional custom `keyId` paired with `--sign-key`.
pub(crate) const SIGN_KEY_ID_FLAG: &str = "--key-id";

/// The name of the plan in `<out>`.
pub(crate) const PLAN_FILE: &str = "plan.bin";
/// The folder of `<out>` the drawn files are in, each named by its hash.
pub(crate) const DRAWN_FOLDER: &str = "sha256";
/// The name of the manifest in `<out>`.
pub(crate) const MANIFEST_FILE: &str = "manifest.json";
/// The compiled bounded operations bundle file in `<out>` (emitted when operations are declared).
pub(crate) const OPERATIONS_FILE: &str = "operations.json";
/// The generated Markdown skill guide in `<out>` (emitted when operations are declared).
pub(crate) const SKILL_FILE: &str = "SKILL.md";
/// The opt-in folder of `<out>` holding compiled recordings (never shipped).
pub(crate) const RECORDINGS_FOLDER: &str = "recordings";
/// The opt-in folder of `<out>` holding AOT web DOM build artifacts.
pub(crate) const WEB_DOM_FOLDER: &str = "web-dom";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Bundle,
    Delivery,
}

/// What the arguments of `build` ask for.
struct Asked {
    folder: PathBuf,
    out: PathBuf,
    json: bool,
    root: Option<String>,
    /// The Experience's id `--experience` gives, if any.
    experience: Option<String>,
    /// Explicit `--format <bundle|delivery>` override.
    format: Option<OutputFormat>,
    /// Explicit `--standalone` / `--platform <standalone|nuxie>` override.
    platform: Option<TargetPlatform>,
    /// Optional `bundleId` for `nux.bundle.v2`.
    bundle_id: Option<String>,
    /// Optional positive `version` integer for `nux.bundle.v2`.
    version: Option<u64>,
    /// Optional normalized `(canonical_utc, unix_secs)` for `createdAt`.
    created_at: Option<(String, i64)>,
    /// Optional normalized canonical UTC string for `expiresAt`.
    expires_at: Option<String>,
    /// Optional positive duration in seconds from `createdAt` for `expiresAt`.
    expires_in_secs: Option<i64>,
    /// Target platform profile for compiled RSTB v4 shader slicing.
    shader_target: RstbTargetProfile,
    /// Whether to write compiled `.nuxrec` artifacts under `recordings/`.
    recordings: bool,
    /// Whether to write AOT web DOM artifacts under `web-dom/`.
    web_dom: bool,
    /// Whether to package into a single deterministic `.nux` archive file.
    archive: bool,
    /// Optional PKCS#8 Ed25519 private key path or `env:VAR` for signing.
    sign_key: Option<String>,
    /// Optional custom `keyId` paired with `--sign-key`.
    key_id: Option<String>,
    /// Optional normalized canonical UTC string for `signature.json`'s `signedAt`.
    signed_at: Option<String>,
    /// Repeatable `--lib <pkg>=<dir>` overrides for external declaration packages.
    libs: Vec<(String, PathBuf)>,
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

    if asked.expires_at.is_some() && asked.expires_in_secs.is_some() {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                format!("`{EXPIRES_AT_FLAG}` and `{EXPIRES_IN_FLAG}` cannot be combined"),
            )],
        );
    }
    if asked.archive && asked.recordings {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                "`--recordings` cannot be combined with `--archive`".to_owned(),
            )],
        );
    }
    if asked.web_dom
        && matches!(
            asked.shader_target,
            RstbTargetProfile::AppleMetal | RstbTargetProfile::AndroidVulkan
        )
    {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                format!(
                    "`{WEB_DOM_FLAG}` cannot be combined with `{SHADER_TARGET_FLAG} {}` (Web DOM bundles require browser shader targets: use `{SHADER_TARGET_FLAG} web` or `{SHADER_TARGET_FLAG} all`)",
                    asked.shader_target.as_str()
                ),
            )],
        );
    }
    if asked.archive && asked.experience.is_some() {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                "`--archive` cannot be combined with `--experience`".to_owned(),
            )],
        );
    }
    if asked.archive && asked.format == Some(OutputFormat::Delivery) {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                "`--archive` cannot be combined with `--format delivery`".to_owned(),
            )],
        );
    }
    if asked.format == Some(OutputFormat::Bundle) && asked.experience.is_some() {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                "`--format bundle` cannot be combined with `--experience` (use `--bundle-id` for standalone bundles)".to_owned(),
            )],
        );
    }
    let has_bundle_metadata_flags = asked.bundle_id.is_some()
        || asked.version.is_some()
        || asked.created_at.is_some()
        || asked.expires_at.is_some()
        || asked.expires_in_secs.is_some();
    if has_bundle_metadata_flags
        && (asked.format == Some(OutputFormat::Delivery) || asked.experience.is_some())
    {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                "`--bundle-id`, `--version`, `--created-at`, `--expires-at`, and `--expires-in` require `--format bundle` (`nux.bundle.v2`) and cannot be combined with `--format delivery` or `--experience`".to_owned(),
            )],
        );
    }
    if asked.platform == Some(TargetPlatform::Nuxie) {
        if asked.format == Some(OutputFormat::Bundle) {
            return said::say(
                out,
                asked.json,
                &[Said::about_line(
                    &said::BAD_VALUE,
                    "`--format bundle` always enforces standalone mode and cannot be combined with `--platform nuxie`".to_owned(),
                )],
            );
        }
        if asked.archive {
            return said::say(
                out,
                asked.json,
                &[Said::about_line(
                    &said::BAD_VALUE,
                    "`--archive` always enforces standalone mode and cannot be combined with `--platform nuxie`".to_owned(),
                )],
            );
        }
        if has_bundle_metadata_flags {
            return said::say(
                out,
                asked.json,
                &[Said::about_line(
                    &said::BAD_VALUE,
                    "`--bundle-id`, `--version`, `--created-at`, `--expires-at`, and `--expires-in` require standalone `--format bundle` and cannot be combined with `--platform nuxie`".to_owned(),
                )],
            );
        }
    }
    if asked.platform == Some(TargetPlatform::Standalone) {
        if asked.format == Some(OutputFormat::Delivery) {
            return said::say(
                out,
                asked.json,
                &[Said::about_line(
                    &said::BAD_VALUE,
                    "`--standalone` / `--platform standalone` cannot be combined with `--format delivery`".to_owned(),
                )],
            );
        }
        if asked.experience.is_some() {
            return said::say(
                out,
                asked.json,
                &[Said::about_line(
                    &said::BAD_VALUE,
                    "`--standalone` / `--platform standalone` cannot be combined with `--experience` (use `--bundle-id` for standalone bundles)".to_owned(),
                )],
            );
        }
    }

    if let Err(said) = check::ensure_folder(&asked.folder) {
        return said::say(out, asked.json, &[said]);
    }
    let project_config = match load_project_config(&asked.folder) {
        Ok(cfg) => cfg,
        Err(said) => return said::say(out, asked.json, &[said]),
    };
    if project_config.as_ref().is_some_and(|c| c.kind == ProjectKind::Lib) {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                "`nux build` cannot build a `[lib]` package directly; consume it from an `[app]` via `[dependencies]`".to_owned(),
            )],
        );
    }
    let libraries = match load_external_libraries(&asked.folder, project_config.as_ref(), &asked.libs) {
        Ok(libraries) => libraries,
        Err(said) => return said::say(out, asked.json, &said),
    };
    let loaded = match check::load_excluding(&asked.folder, &libraries.excluded_dirs) {
        Ok(loaded) => loaded,
        Err(said) => return said::say(out, asked.json, &said),
    };

    // Honor `[signing].key_env` from `nux.toml` when `--sign-key` is omitted and
    // that environment variable is exported on the caller.
    let effective_sign_key: Option<String> = asked.sign_key.clone().or_else(|| {
        project_config
            .as_ref()
            .and_then(|c| c.signing_key_env.as_deref())
            .filter(|var| std::env::var_os(var).is_some())
            .map(|var| format!("env:{var}"))
    });

    if asked.signed_at.is_some() && effective_sign_key.is_none() {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                format!("`{SIGNED_AT_FLAG}` requires `{SIGN_KEY_FLAG}` (or an exported `[signing].key_env` in `nux.toml`)"),
            )],
        );
    }
    if asked.key_id.is_some() && effective_sign_key.is_none() {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                format!("`{SIGN_KEY_ID_FLAG}` requires `{SIGN_KEY_FLAG}` (or an exported `[signing].key_env` in `nux.toml`)"),
            )],
        );
    }

    let catalog = match &project_config {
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
    let budget = project_config
        .as_ref()
        .map_or(AdmissionBudget::Mobile, |c| c.budget);
    let allow_hatches = project_config.as_ref().is_some_and(|c| c.host_hatches);
    let requires_bundle = project_config
        .as_ref()
        .is_some_and(|c| c.check_delivery_compatible().is_err());

    if requires_bundle {
        if asked.format == Some(OutputFormat::Delivery) {
            let reason = project_config
                .as_ref()
                .and_then(|c| c.check_delivery_compatible().err())
                .unwrap_or_else(|| {
                    "`--format delivery` cannot be used with a standalone catalog or host features (use `--format bundle`)"
                        .to_owned()
                });
            return said::say(
                out,
                asked.json,
                &[Said::about_line(&said::BAD_VALUE, reason)],
            );
        }
        if asked.experience.is_some() {
            return said::say(
                out,
                asked.json,
                &[Said::about_line(
                    &said::BAD_VALUE,
                    "`--experience` cannot be used with a standalone catalog, non-mobile budget, `[host]`, or `[modules]` in `nux.toml` (use `--bundle-id`)".to_owned(),
                )],
            );
        }
    }

    let config_platform = project_config.as_ref().and_then(|c| c.platform);
    let output_format = if let Some(explicit) = asked.format {
        explicit
    } else if asked.experience.is_some() {
        OutputFormat::Delivery
    } else if requires_bundle
        || asked.archive
        || has_bundle_metadata_flags
        || asked.platform == Some(TargetPlatform::Standalone)
    {
        OutputFormat::Bundle
    } else if asked.platform == Some(TargetPlatform::Nuxie) {
        OutputFormat::Delivery
    } else if config_platform == Some(TargetPlatform::Standalone) {
        OutputFormat::Bundle
    } else {
        OutputFormat::Delivery
    };
    if output_format == OutputFormat::Bundle
        && project_config
            .as_ref()
            .and_then(|c| c.catalog)
            .is_some_and(|c| !c.is_standalone())
    {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                "`--format bundle` cannot be combined with `[app].catalog = \"hosted\"` in `nux.toml`".to_owned(),
            )],
        );
    }
    let effective_catalog = match output_format {
        OutputFormat::Bundle if !catalog.is_standalone() => CatalogSpec::STANDALONE,
        OutputFormat::Delivery => CatalogSpec::HOSTED,
        _ => catalog,
    };

    if output_format == OutputFormat::Delivery && asked.web_dom && effective_sign_key.is_some() {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                "`--web-dom` cannot be combined with `--sign-key` under `--format delivery` (`nuxie.nux-publication.v1`); pass `--format bundle` so `nux.bundle.v2` binds Web DOM digests in the signed manifest".to_owned(),
            )],
        );
    }
    if !asked.archive && effective_sign_key.is_some() {
        if !asked.web_dom && asked.out.join(WEB_DOM_FOLDER).symlink_metadata().is_ok() {
            return said::say(
                out,
                asked.json,
                &[Said::about_line(
                    &said::BAD_VALUE,
                    format!(
                        "refusing to write a signed directory bundle to '{}' while existing unbound `web-dom/` artifacts are present; remove `web-dom/` or build into a fresh directory",
                        lossy(asked.out.as_os_str())
                    ),
                )],
            );
        }
        if asked.web_dom {
            if let Err(said) = ensure_clean_web_dom_dir_for_signing(&asked.out) {
                return said::say(out, asked.json, &[said]);
            }
        }
    }

    let root_name = asked
        .root
        .clone()
        .or_else(|| project_config.as_ref().and_then(|c| c.root.clone()))
        .unwrap_or_else(|| ROOT.to_string());
    let resolved_bundle_id = asked
        .bundle_id
        .clone()
        .or_else(|| project_config.as_ref().and_then(|c| c.bundle_id.clone()));
    let resolved_version = asked
        .version
        .or_else(|| project_config.as_ref().and_then(|c| c.version));

    let handed: Vec<(&str, &str)> = loaded.files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let rows: Vec<Asset<'_>> = loaded.assets.iter().map(|(path, kind, bytes)| Asset { path: path.as_str(), kind: *kind, bytes: *bytes }).collect();
    let owned_media = check::load_resolved_media(&asked.folder, &loaded.assets);
    let resolved_media: Vec<ResolvedMedia<'_>> = owned_media.iter().map(check::OwnedResolvedMedia::as_resolved).collect();
    let drawings = crate::symbols::symbol_drawings();
    let experience = match output_format {
        OutputFormat::Delivery => asked.experience.clone().unwrap_or_else(|| check::label(&asked.folder)),
        OutputFormat::Bundle => resolved_bundle_id.clone().unwrap_or_else(|| check::label(&asked.folder)),
    };
    let header = primer_folder::header(&experience);
    let pkg_buffers = libraries.graph.buffers();
    let borrowed_pkgs = pkg_buffers.build(&libraries.graph);
    let external = borrowed_pkgs.as_external_packages();
    let host_modules: Vec<&str> = project_config
        .as_ref()
        .map(|c| c.modules.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let target_refs: Vec<&str> = project_config
        .as_ref()
        .and_then(|c| c.targets.as_deref())
        .map(|targets| targets.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let declared_caps_storage: Option<Vec<&str>> = project_config
        .as_ref()
        .and_then(|c| c.required_capabilities.as_deref())
        .map(|caps| caps.iter().map(String::as_str).collect());
    let host_features = HostFeatures {
        allow_hatches,
        allow_host_modules: !host_modules.is_empty(),
        host_modules: &host_modules,
    };
    let built = match primer_folder::compile_with_options(
        &Folder { root: &root_name, header, files: &handed, assets: &rows, drawings: &drawings },
        CompileOptions {
            media: &resolved_media,
            packages: external,
            catalog: effective_catalog,
            budget,
            host_features,
            targets: &target_refs,
            declared_capabilities: declared_caps_storage.as_deref(),
            library_package: None,
            library_exports: None,
        },
    ) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => {
            let lib_texts = libraries.module_texts();
            let all_texts: Vec<(&str, &str)> = handed
                .iter()
                .copied()
                .chain(lib_texts.iter().map(|(p, t)| (p.as_str(), t.as_str())))
                .collect();
            return refused_said(out, &refused, &all_texts, asked.json);
        }
    };
    let resolved_media_paths: BTreeSet<&str> = owned_media
        .iter()
        .flat_map(|item| {
            std::iter::once(item.path.as_str())
                .chain(item.poster.iter().map(|poster| poster.path.as_str()))
        })
        .collect();
    let publication = primer_folder::publication_for_target(&built, asked.shader_target, |path| {
        if path.starts_with(MEDIA_ASSET_PREFIX) && !resolved_media_paths.contains(path) {
            return Err(format!(
                "generated media asset `{path}` was not resolved and verified from `media.lock`"
            ));
        }
        let disk_path = libraries
            .resolve_drawn_asset(path)
            .unwrap_or_else(|| on_disk(&asked.folder, path));
        let meta = fs::symlink_metadata(&disk_path).map_err(|error| error.to_string())?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err("it is not a regular file".to_owned());
        }
        let bytes = fs::read(&disk_path).map_err(|error| error.to_string())?;
        if let Some(expected_hash) = media_asset_hash(path)
            && nux_bundle_verify::sha256_hex(&bytes) != expected_hash
        {
            return Err(format!(
                "generated media asset `{path}` changed on disk and no longer matches its SHA-256 digest"
            ));
        }
        Ok(bytes)
    });
    let publication = match publication {
        Ok(publication) => publication,
        Err(unread) => return said::say(out, asked.json, &[check::unreadable(unread.path, &unread.error)]),
    };
    if output_format == OutputFormat::Bundle
        && let Some(reason) = standalone_cloud_dependency_reason(&built, &publication)
    {
        return fail_op(
            out,
            asked.json,
            "build.internal_standalone_invariant",
            &format!(
                "internal error: standalone build passed the compiler gate but emitted cloud dependency ({reason})"
            ),
        );
    }

    let web_dom_files = if asked.web_dom {
        let allow_host_features = effective_catalog.allows_host_features()
            && (host_features.allow_hatches || host_features.allow_host_modules);
        let allow_library_widgets = effective_catalog.allows_library_widgets();
        match compile_web_dom_files(
            &asked.out,
            &built,
            &publication,
            allow_host_features,
            allow_library_widgets,
        ) {
            Ok(files) => files,
            Err(said) => return said::say(out, asked.json, &[said]),
        }
    } else {
        Vec::new()
    };

    // Only consult `SOURCE_DATE_EPOCH` when a build or signature timestamp actually
    // falls back to it, so unrelated/empty values never break delivery builds or
    // builds with explicit timestamps.
    let needs_sde = (output_format == OutputFormat::Bundle && asked.created_at.is_none())
        || (effective_sign_key.is_some() && asked.signed_at.is_none());
    let sde = if needs_sde {
        match source_date_epoch_utc() {
            Ok(val) => val,
            Err(msg) => return said::say(out, asked.json, &[Said::about_line(&said::BAD_VALUE, msg)]),
        }
    } else {
        None
    };

    if output_format == OutputFormat::Delivery && !built.exported_operations.is_empty() {
        return said::say(
            out,
            asked.json,
            &[Said::about_line(
                &said::BAD_VALUE,
                "projects declaring `export operation` require `--format bundle` so `operations.json` and `SKILL.md` are bound into the signed manifest".to_owned(),
            )],
        );
    }

    let manifest = match output_format {
        OutputFormat::Delivery => publication.manifest(name_in_out),
        OutputFormat::Bundle => {
            let (created_at_str, created_at_secs) = match &asked.created_at {
                Some(pair) => pair.clone(),
                None => match &sde {
                    Some(pair) => pair.clone(),
                    None => {
                        let now = now_unix_secs();
                        (format_rfc3339_utc(now), now)
                    }
                },
            };
            let expires_at = match &asked.expires_at {
                Some(ts) => Some(ts.clone()),
                None => match asked.expires_in_secs {
                    Some(dur) => {
                        let Some(exp_secs) = created_at_secs.checked_add(dur) else {
                            return said::say(
                                out,
                                asked.json,
                                &[Said::about_line(
                                    &said::BAD_VALUE,
                                    "computed expiration timestamp overflows 64-bit seconds".to_owned(),
                                )],
                            );
                        };
                        match format_checked_rfc3339_utc(exp_secs) {
                            Ok(ts) => Some(ts),
                            Err(msg) => {
                                return said::say(
                                    out,
                                    asked.json,
                                    &[Said::about_line(&said::BAD_VALUE, msg)],
                                );
                            }
                        }
                    }
                    None => None,
                },
            };
            let v2 = publication.bundle_manifest_v2(
                &built,
                name_in_out,
                &BundleManifestOptions {
                    bundle_id: resolved_bundle_id.as_deref(),
                    version: resolved_version,
                    mode: "standalone",
                    host: project_config.as_ref().and_then(|c| c.host.as_deref()),
                    created_at: &created_at_str,
                    expires_at: expires_at.as_deref(),
                    compiler_version: env!("CARGO_PKG_VERSION"),
                    compiler_commit: None,
                    web_dom: &web_dom_files,
                    package_lock: &libraries.graph.packages,
                },
            );
            if let Err(error) = nux_bundle_verify::parse_manifest_with_size_policy(
                v2.as_bytes(),
                nux_bundle_verify::ManifestSizePolicy::standalone(),
            ) {
                return fail_verify_error(out, asked.json, "build", &error);
            }
            v2
        }
    };

    let signature_envelope = if let Some(spec) = &effective_sign_key {
        let keypair = match crate::signing::load_signing_key(spec) {
            Ok(kp) => kp,
            Err(error) => {
                return said::say(
                    out,
                    asked.json,
                    &[Said::about_line(&said::UNREADABLE, error)],
                );
            }
        };
        let resolved_key_id = asked
            .key_id
            .as_deref()
            .or_else(|| project_config.as_ref().and_then(|c| c.signing_key_id.as_deref()));
        let signed_at = asked
            .signed_at
            .clone()
            .or_else(|| sde.as_ref().map(|(ts, _)| ts.clone()))
            .unwrap_or_else(utc_now_rfc3339);
        match nux_bundle_verify::SignatureEnvelope::sign_manifest(
            manifest.as_bytes(),
            &keypair,
            resolved_key_id,
            &signed_at,
        ) {
            Ok(env) => Some(env),
            Err(error) => {
                return said::say(
                    out,
                    asked.json,
                    &[Said::about_line(&said::BAD_VALUE, error.to_string())],
                );
            }
        }
    } else {
        None
    };

    if asked.archive {
        if let Err(said) = write_archive_out(
            &asked.out,
            &publication,
            &manifest,
            signature_envelope.as_ref(),
            &web_dom_files,
        ) {
            return said::say(out, asked.json, &[said]);
        }
    } else {
        if signature_envelope.is_some() {
            if let Err(said) = validate_signed_dir_targets(&asked.out, &publication, &web_dom_files) {
                return said::say(out, asked.json, &[said]);
            }
        }
        if let Err(said) = write(&asked.out, &publication, &manifest, &web_dom_files, output_format) {
            return said::say(out, asked.json, &[said]);
        }
        if let Some(env) = &signature_envelope {
            let sig_path = asked.out.join("signature.json");
            if let Err(error) = fs::write(&sig_path, env.to_canonical_json().as_bytes()) {
                return said::say(out, asked.json, &[not_written(&sig_path, &error.to_string())]);
            }
        } else {
            // Clear any stale Nux `signature.json` sidecar left by an earlier signed build
            // in the same directory while preserving unrelated files named `signature.json`.
            let sig_path = asked.out.join("signature.json");
            if let Err(said) = remove_nux_signature_sidecar_if_owned(&sig_path) {
                return said::say(out, asked.json, &[said]);
            }
        }
        if asked.recordings
            && let Err(said) = write_recordings(&asked.out, &built)
        {
            return said::say(out, asked.json, &[said]);
        }
    }
    let shown = lossy(asked.out.as_os_str());
    let written = if asked.json {
        if let Some(env) = &signature_envelope {
            format!(
                "{{\"written\":{},\"manifest\":{},\"signature\":{}}}\n",
                json_string(&shown),
                manifest.trim_end(),
                env.to_canonical_json().trim_end()
            )
        } else {
            format!("{{\"written\":{},\"manifest\":{}}}\n", json_string(&shown), manifest.trim_end())
        }
    } else {
        format!("{}\n", wrote(&publication, &shown))
    };
    let _ = out.write_all(written.as_bytes());
    CLEAN
}

/// Returns a diagnostic reason if `built` / `publication` depends on Nuxie
/// Cloud (server bytecode, cloud `nuxie/*` libraries, `goal`, or `server`-side
/// externs/resources/entries/facts) and therefore cannot be labeled `standalone`.
fn standalone_cloud_dependency_reason(
    built: &primer_folder::Built,
    publication: &Publication,
) -> Option<String> {
    if publication.server.is_some() {
        return Some("program compiles server bytecode (`send server` steps)".to_owned());
    }
    if built.goal().is_some() {
        return Some("program declares a top-level `goal`".to_owned());
    }
    for lib in &built.libraries {
        if lib.starts_with("nuxie/") {
            return Some(format!("program imports cloud library `{lib}`"));
        }
    }
    let tables = built.loaded_plan().tables();
    if let Some(ext) = tables.externs.iter().find(|row| row.place == primer_plan::Place::Server) {
        let name = tables.string(ext.name).unwrap_or("server_extern");
        return Some(format!("program declares server extern `{name}`"));
    }
    if let Some(res) = tables.resources.iter().find(|row| row.from == primer_plan::Place::Server) {
        let name = tables.string(res.name).unwrap_or("server_resource");
        return Some(format!("program declares server resource `{name}`"));
    }
    if tables.entries.iter().any(|row| row.starts == primer_plan::Place::Server) {
        return Some("program declares a server-side entry trigger".to_owned());
    }
    if tables.facts.iter().any(|row| row.call.is_some()) {
        return Some("program reads a server-evaluated fact".to_owned());
    }
    None
}

/// What a refused build prints: the compiler's text form followed by
/// [`STUCK`], or its JSON form, as `nux check` prints them.
fn refused_said(out: &mut dyn Write, refused: &Refused, handed: &[(&str, &str)], json: bool) -> i32 {
    let written = if json { format!("{}\n", refused.json()) } else { format!("{}{STUCK}", refused.text(handed)) };
    let _ = out.write_all(written.as_bytes());
    REFUSED
}

/// Where each file of a publication is in `<out>`, as the manifest names
/// it: a drawn file under [`DRAWN_FOLDER`] by its hash.
pub(crate) fn name_in_out(role: Role, file: &Stored) -> String {
    match role {
        Role::Plan => PLAN_FILE.to_string(),
        Role::Drawn => format!("{DRAWN_FOLDER}/{}", file.sha256),
    }
}

/// A path in the folder, `/` between its parts, as a path on disk.
fn on_disk(folder: &Path, path: &str) -> PathBuf {
    path.split('/').fold(folder.to_path_buf(), |at, part| at.join(part))
}

/// Validates every output target of a signed directory build against the same
/// symlink/path rules enforced by `nux_bundle_verify::verify_directory_bundle`
/// before writing any files to `out`.
fn validate_signed_dir_targets(
    out: &Path,
    publication: &Publication,
    web_dom_files: &[WebDomFile],
) -> Result<(), Said> {
    nux_bundle_verify::validate_directory_write_target(out, PLAN_FILE)
        .map_err(|error| not_written(&on_disk(out, PLAN_FILE), &error.to_string()))?;
    for drawn in &publication.drawn {
        let key = name_in_out(Role::Drawn, &drawn.file);
        nux_bundle_verify::validate_directory_write_target(out, &key)
            .map_err(|error| not_written(&on_disk(out, &key), &error.to_string()))?;
    }
    for web_file in web_dom_files {
        nux_bundle_verify::validate_directory_write_target(out, &web_file.key)
            .map_err(|error| not_written(&on_disk(out, &web_file.key), &error.to_string()))?;
    }
    if publication.operations.is_some() {
        nux_bundle_verify::validate_directory_write_target(out, OPERATIONS_FILE)
            .map_err(|error| not_written(&on_disk(out, OPERATIONS_FILE), &error.to_string()))?;
    }
    if publication.generated_skill_md.is_some() {
        nux_bundle_verify::validate_directory_write_target(out, SKILL_FILE)
            .map_err(|error| not_written(&on_disk(out, SKILL_FILE), &error.to_string()))?;
    }
    nux_bundle_verify::validate_directory_write_target(out, MANIFEST_FILE)
        .map_err(|error| not_written(&on_disk(out, MANIFEST_FILE), &error.to_string()))?;
    nux_bundle_verify::validate_directory_write_target(out, "signature.json")
        .map_err(|error| not_written(&out.join("signature.json"), &error.to_string()))?;
    Ok(())
}

/// Ensures an existing `web-dom/` directory inside a signed `--web-dom` build
/// target is not a symlink and contains no extra unbound files or subdirectories.
fn ensure_clean_web_dom_dir_for_signing(out: &Path) -> Result<(), Said> {
    let dir = out.join(WEB_DOM_FOLDER);
    let meta = match fs::symlink_metadata(&dir) {
        Ok(m) => m,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(not_written(&dir, &error.to_string())),
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(Said::about_line(
            &said::BAD_VALUE,
            format!(
                "refusing to write signed `web-dom/` artifacts because `{}` is not a regular directory",
                dir.display()
            ),
        ));
    }
    let entries = fs::read_dir(&dir).map_err(|error| not_written(&dir, &error.to_string()))?;
    for entry_res in entries {
        let entry = entry_res.map_err(|error| not_written(&dir, &error.to_string()))?;
        let name = lossy(&entry.file_name());
        let entry_meta = fs::symlink_metadata(entry.path())
            .map_err(|error| not_written(&entry.path(), &error.to_string()))?;
        if entry_meta.file_type().is_symlink()
            || !entry_meta.file_type().is_file()
            || !matches!(name.as_str(), "bundle.mjs" | "bundle.css" | "manifest.json")
        {
            return Err(Said::about_line(
                &said::BAD_VALUE,
                format!(
                    "refusing to write signed `web-dom/` bundle while unbound entry `{WEB_DOM_FOLDER}/{name}` exists in `{}`",
                    out.display()
                ),
            ));
        }
    }
    Ok(())
}

/// Removes an existing `signature.json` sidecar only when it is a regular
/// (non-symlink) file declaring Nux's `nux.signature.v1` schema, leaving
/// unrelated files named `signature.json` intact on unsigned directory builds.
fn remove_nux_signature_sidecar_if_owned(sig_path: &Path) -> Result<(), Said> {
    let meta = match fs::symlink_metadata(sig_path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(not_written(sig_path, &error.to_string())),
    };
    if !meta.file_type().is_file() || meta.len() > nux_bundle_verify::MAX_SIGNATURE_BYTES as u64 {
        return Ok(());
    }
    let bytes = fs::read(sig_path).map_err(|error| not_written(sig_path, &error.to_string()))?;
    if nux_bundle_verify::is_nux_signature_envelope_bytes(&bytes) {
        if let Err(error) = fs::remove_file(sig_path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(not_written(sig_path, &error.to_string()));
        }
    }
    Ok(())
}

/// Writes `publication`, optional `web_dom_files`, and `manifest` into `out`,
/// made when missing. The manifest is written last, so a manifest there names
/// files already on disk.
fn write(
    out: &Path,
    publication: &Publication,
    manifest: &str,
    web_dom_files: &[WebDomFile],
    output_format: OutputFormat,
) -> Result<(), Said> {
    let put = |name: &str, bytes: &[u8]| {
        let path = on_disk(out, name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| not_written(parent, &error.to_string()))?;
        }
        fs::write(&path, bytes).map_err(|error| not_written(&path, &error.to_string()))
    };
    fs::create_dir_all(out).map_err(|error| not_written(out, &error.to_string()))?;
    put(PLAN_FILE, &publication.plan.bytes)?;
    for drawn in &publication.drawn {
        put(&name_in_out(Role::Drawn, &drawn.file), &drawn.file.bytes)?;
    }
    for web_file in web_dom_files {
        put(&web_file.key, &web_file.file.bytes)?;
    }
    if output_format == OutputFormat::Bundle {
        if let Some(ops) = &publication.operations {
            put(OPERATIONS_FILE, &ops.bytes)?;
        }
        if let Some(skill) = &publication.generated_skill_md {
            put(SKILL_FILE, &skill.bytes)?;
        }
    }
    put(MANIFEST_FILE, manifest.as_bytes())
}

/// Writes compiled recordings into `<out>/recordings/<Component>.nuxrec` plus
/// `<out>/recordings/manifest.json` when `--recordings` is passed. Never alters
/// `plan.bin` or the shipped `manifest.json`.
fn write_recordings(out: &Path, built: &primer_folder::Built) -> Result<(), Said> {
    let dir = out.join(RECORDINGS_FOLDER);
    fs::create_dir_all(&dir).map_err(|error| not_written(&dir, &error.to_string()))?;
    let mut entries = Vec::with_capacity(built.recordings.len());
    for recording in &built.recordings {
        let Some(encoded) = built.encode_recording(&recording.component) else {
            continue;
        };
        let bytes = encoded.map_err(|error| not_written(&dir, &error.to_string()))?;
        let artifact = format!("{}.nuxrec", recording.component);
        let path = dir.join(&artifact);
        fs::write(&path, &bytes).map_err(|error| not_written(&path, &error.to_string()))?;
        let assets: Vec<String> = recording
            .artboard
            .assets
            .iter()
            .map(|asset| match asset {
                primer_folder::SceneAsset::PlatformFont { italic } => {
                    format!("{{\"kind\":\"platformFont\",\"italic\":{italic}}}")
                }
                primer_folder::SceneAsset::Font { path } => {
                    format!("{{\"kind\":\"font\",\"path\":{}}}", json_string(path))
                }
                primer_folder::SceneAsset::Picture { path, .. } => {
                    format!("{{\"kind\":\"picture\",\"path\":{}}}", json_string(path))
                }
                primer_folder::SceneAsset::Video { path, .. } => {
                    format!("{{\"kind\":\"video\",\"path\":{}}}", json_string(path))
                }
                primer_folder::SceneAsset::Script { path } => {
                    format!("{{\"kind\":\"script\",\"path\":{}}}", json_string(path))
                }
                primer_folder::SceneAsset::Shader { path } => {
                    format!("{{\"kind\":\"shader\",\"path\":{}}}", json_string(path))
                }
                primer_folder::SceneAsset::Model3d { path } => {
                    format!("{{\"kind\":\"model3d\",\"path\":{}}}", json_string(path))
                }
                primer_folder::SceneAsset::Audio { path } => {
                    format!("{{\"kind\":\"audio\",\"path\":{}}}", json_string(path))
                }
            })
            .collect();
        let audio: Vec<String> = recording
            .tags
            .iter()
            .filter(|tag| tag.tag == "recording-audio")
            .filter_map(|tag| match tag.attribute("file") {
                Some(primer_compile::RecordingValue::File(path)) => Some(json_string(path)),
                _ => None,
            })
            .collect();
        entries.push(format!(
            "{{\"component\":{},\"file\":{},\"artifact\":{},\"width\":{},\"height\":{},\"keyframes\":{},\"durationMs\":{},\"workStartMs\":{},\"workEndMs\":{},\"assets\":[{}],\"audio\":[{}]}}",
            json_string(&recording.component),
            json_string(&recording.file),
            json_string(&format!("{RECORDINGS_FOLDER}/{artifact}")),
            recording.width,
            recording.height,
            json_string(&recording.keyframes),
            recording.duration_ms,
            recording.work_start_ms,
            recording.work_end_ms,
            assets.join(","),
            audio.join(","),
        ));
    }
    let manifest_path = dir.join(MANIFEST_FILE);
    let manifest = format!("{{\"recordings\":[{}]}}\n", entries.join(","));
    fs::write(&manifest_path, manifest.as_bytes()).map_err(|error| not_written(&manifest_path, &error.to_string()))
}

/// Compiles the built plan into AOT web DOM files (`web-dom/bundle.mjs`,
/// `web-dom/bundle.css`, `web-dom/manifest.json`) ready to bind into
/// `nux.bundle.v2`'s `webDom.files[]` and write to disk or archive.
fn compile_web_dom_files(
    out: &Path,
    built: &primer_folder::Built,
    publication: &Publication,
    allow_host_features: bool,
    allow_library_widgets: bool,
) -> Result<Vec<WebDomFile>, Said> {
    let dir = out.join(WEB_DOM_FOLDER);
    let mut asset_digests = BTreeMap::new();
    for drawn in &publication.drawn {
        if drawn.kind == DrawnKind::Font {
            asset_digests.insert(drawn.path.clone(), drawn.file.sha256.clone());
        }
    }
    let web_dom_options = primer_web_dom::CompileOptions {
        asset_digests,
        embed_styles_css: false,
        allow_host_features,
        allow_library_widgets,
        element_sources: BTreeMap::new(),
    };
    let bundle = primer_web_dom::compile_plan_with_options(built.loaded_plan(), &web_dom_options)
        .map_err(|error| not_written(&dir, &error.to_string()))?;
    Ok(vec![
        WebDomFile {
            key: format!("{WEB_DOM_FOLDER}/bundle.css"),
            content_type: "text/css; charset=utf-8",
            file: Stored::of(bundle.styles_css.into_bytes()),
        },
        WebDomFile {
            key: format!("{WEB_DOM_FOLDER}/bundle.mjs"),
            content_type: "text/javascript; charset=utf-8",
            file: Stored::of(bundle.module_js.into_bytes()),
        },
        WebDomFile {
            key: format!("{WEB_DOM_FOLDER}/manifest.json"),
            content_type: "application/json",
            file: Stored::of(bundle.manifest.to_json().into_bytes()),
        },
    ])
}

/// Packs `publication`, `manifest`, optional `signature.json`, and optional
/// `web-dom/` files into a single deterministic `.nux` ZIP archive at `out`.
fn write_archive_out(
    out: &Path,
    publication: &Publication,
    manifest: &str,
    signature: Option<&nux_bundle_verify::SignatureEnvelope>,
    web_dom_files: &[WebDomFile],
) -> Result<(), Said> {
    let mut owned: Vec<(String, Vec<u8>)> = Vec::new();
    let mut seen_keys: BTreeSet<String> = BTreeSet::new();
    owned.push((PLAN_FILE.to_owned(), publication.plan.bytes.clone()));
    for drawn in &publication.drawn {
        let key = name_in_out(Role::Drawn, &drawn.file);
        if seen_keys.insert(key.clone()) {
            owned.push((key, drawn.file.bytes.clone()));
        }
    }
    owned.push((MANIFEST_FILE.to_owned(), manifest.as_bytes().to_vec()));
    if let Some(env) = signature {
        owned.push(("signature.json".to_owned(), env.to_canonical_json().into_bytes()));
    }
    for web_file in web_dom_files {
        owned.push((web_file.key.clone(), web_file.file.bytes.clone()));
    }
    if let Some(ops) = &publication.operations {
        owned.push((OPERATIONS_FILE.to_owned(), ops.bytes.clone()));
    }
    if let Some(skill) = &publication.generated_skill_md {
        owned.push((SKILL_FILE.to_owned(), skill.bytes.clone()));
    }
    let refs: Vec<(&str, &[u8])> = owned.iter().map(|(k, v)| (k.as_str(), v.as_slice())).collect();
    let archive_bytes = nux_bundle_verify::write_archive(&refs)
        .map_err(|error| not_written(out, &error.to_string()))?;
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| not_written(parent, &error.to_string()))?;
    }
    fs::write(out, &archive_bytes).map_err(|error| not_written(out, &error.to_string()))
}

/// The line the text form prints: what was written, and where.
fn wrote(publication: &Publication, shown: &str) -> String {
    let mut files = vec![PLAN_FILE.to_string()];
    match publication.drawn.len() {
        0 => {}
        1 => files.push(format!("1 file the views draw under {DRAWN_FOLDER}/")),
        count => files.push(format!("{count} files the views draw under {DRAWN_FOLDER}/")),
    }
    let listed = match files.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => files.join(""),
    };
    format!("Wrote {listed} to `{shown}`, each named in {MANIFEST_FILE}.")
}

/// The arguments of `build`: a folder, then the folder it writes into,
/// and `--json`, `--root <name>` and `--experience <id>`, each at most
/// once, in any order.
fn asked(args: &[OsString]) -> Result<Asked, Said> {
    let (mut folder, mut out, mut json, mut root): (Option<PathBuf>, Option<PathBuf>, bool, Option<String>) = (None, None, false, None);
    let mut experience: Option<String> = None;
    let mut format: Option<OutputFormat> = None;
    let mut standalone_flag = false;
    let mut platform_flag: Option<TargetPlatform> = None;
    let mut bundle_id: Option<String> = None;
    let mut version: Option<u64> = None;
    let mut created_at: Option<(String, i64)> = None;
    let mut expires_at: Option<String> = None;
    let mut expires_in_secs: Option<i64> = None;
    let mut shader_target: Option<RstbTargetProfile> = None;
    let mut recordings = false;
    let mut web_dom = false;
    let mut archive = false;
    let mut sign_key: Option<String> = None;
    let mut key_id: Option<String> = None;
    let mut signed_at: Option<String> = None;
    let mut libs: Vec<(String, PathBuf)> = Vec::new();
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
        } else if arg == FORMAT_FLAG {
            if format.is_some() {
                return Err(twice(FORMAT_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let s = lossy(value);
                    format = Some(match s.as_str() {
                        "bundle" => OutputFormat::Bundle,
                        "delivery" => OutputFormat::Delivery,
                        _ => {
                            return Err(Said::about_line(
                                &said::BAD_VALUE,
                                format!("`{FORMAT_FLAG}` takes `bundle` or `delivery`, not `{s}`"),
                            ));
                        }
                    });
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{FORMAT_FLAG}` has no format (`bundle` or `delivery`) after it"),
                    ));
                }
            }
        } else if arg == BUNDLE_ID_FLAG {
            if bundle_id.is_some() {
                return Err(twice(BUNDLE_ID_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let s = lossy(value);
                    if s.trim().is_empty() {
                        return Err(Said::about_line(
                            &said::BAD_VALUE,
                            format!("`{BUNDLE_ID_FLAG}` must not be empty"),
                        ));
                    }
                    bundle_id = Some(s);
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{BUNDLE_ID_FLAG}` has no id after it"),
                    ));
                }
            }
        } else if arg == VERSION_FLAG {
            if version.is_some() {
                return Err(twice(VERSION_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let s = lossy(value);
                    let valid = !s.is_empty()
                        && s.bytes().all(|b| b.is_ascii_digit())
                        && !(s.len() > 1 && s.starts_with('0'));
                    let parsed = if valid { s.parse::<u64>().ok() } else { None };
                    match parsed {
                        Some(v) if (1..=MAX_BUNDLE_VERSION).contains(&v) => version = Some(v),
                        _ => {
                            return Err(Said::about_line(
                                &said::BAD_VALUE,
                                format!("`{VERSION_FLAG}` expects a positive integer in 1..={MAX_BUNDLE_VERSION}, not `{s}`"),
                            ));
                        }
                    }
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{VERSION_FLAG}` has no version number after it"),
                    ));
                }
            }
        } else if arg == CREATED_AT_FLAG {
            if created_at.is_some() {
                return Err(twice(CREATED_AT_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let s = lossy(value);
                    match normalize_whole_second_rfc3339_utc(&s) {
                        Ok(pair) => created_at = Some(pair),
                        Err(msg) => {
                            return Err(Said::about_line(
                                &said::BAD_VALUE,
                                format!("`{CREATED_AT_FLAG}`: {msg}"),
                            ));
                        }
                    }
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{CREATED_AT_FLAG}` has no timestamp after it"),
                    ));
                }
            }
        } else if arg == EXPIRES_AT_FLAG {
            if expires_at.is_some() {
                return Err(twice(EXPIRES_AT_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let s = lossy(value);
                    match normalize_whole_second_rfc3339_utc(&s) {
                        Ok((normalized, _)) => expires_at = Some(normalized),
                        Err(msg) => {
                            return Err(Said::about_line(
                                &said::BAD_VALUE,
                                format!("`{EXPIRES_AT_FLAG}`: {msg}"),
                            ));
                        }
                    }
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{EXPIRES_AT_FLAG}` has no timestamp after it"),
                    ));
                }
            }
        } else if arg == EXPIRES_IN_FLAG {
            if expires_in_secs.is_some() {
                return Err(twice(EXPIRES_IN_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let s = lossy(value);
                    match parse_duration_secs(&s) {
                        Ok(secs) => expires_in_secs = Some(secs),
                        Err(msg) => {
                            return Err(Said::about_line(
                                &said::BAD_VALUE,
                                format!("`{EXPIRES_IN_FLAG}`: {msg}"),
                            ));
                        }
                    }
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{EXPIRES_IN_FLAG}` has no duration after it"),
                    ));
                }
            }
        } else if arg == SIGNED_AT_FLAG {
            if signed_at.is_some() {
                return Err(twice(SIGNED_AT_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let s = lossy(value);
                    match normalize_whole_second_rfc3339_utc(&s) {
                        Ok((normalized, _)) => signed_at = Some(normalized),
                        Err(msg) => {
                            return Err(Said::about_line(
                                &said::BAD_VALUE,
                                format!("`{SIGNED_AT_FLAG}`: {msg}"),
                            ));
                        }
                    }
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{SIGNED_AT_FLAG}` has no timestamp after it"),
                    ));
                }
            }
        } else if arg == SHADER_TARGET_FLAG {
            if shader_target.is_some() {
                return Err(twice(SHADER_TARGET_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let s = lossy(value);
                    match RstbTargetProfile::parse_name(&s) {
                        Some(profile) => shader_target = Some(profile),
                        None => {
                            return Err(Said::about_line(
                                &said::BAD_VALUE,
                                format!(
                                    "`{SHADER_TARGET_FLAG}` takes `all`, `apple`, `android`, or `web`, not `{s}`"
                                ),
                            ));
                        }
                    }
                }
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!(
                            "`{SHADER_TARGET_FLAG}` has no target (`all`, `apple`, `android`, or `web`) after it"
                        ),
                    ));
                }
            }
        } else if arg == RECORDINGS_FLAG {
            if recordings {
                return Err(twice(RECORDINGS_FLAG));
            }
            recordings = true;
        } else if arg == WEB_DOM_FLAG {
            if web_dom {
                return Err(twice(WEB_DOM_FLAG));
            }
            web_dom = true;
        } else if arg == ARCHIVE_FLAG {
            if archive {
                return Err(twice(ARCHIVE_FLAG));
            }
            archive = true;
        } else if arg == SIGN_KEY_FLAG {
            if sign_key.is_some() {
                return Err(twice(SIGN_KEY_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => sign_key = Some(lossy(value)),
                None => return Err(Said::about_line(&said::NO_VALUE, format!("`{SIGN_KEY_FLAG}` has no key path or env:VAR after it"))),
            }
        } else if arg == SIGN_KEY_ID_FLAG {
            if key_id.is_some() {
                return Err(twice(SIGN_KEY_ID_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => key_id = Some(lossy(value)),
                None => return Err(Said::about_line(&said::NO_VALUE, format!("`{SIGN_KEY_ID_FLAG}` has no id after it"))),
            }
        } else if arg == ROOT_FLAG {
            if root.is_some() {
                return Err(twice(ROOT_FLAG));
            }
            match rest.next().filter(|name| !is_flag(name)) {
                Some(name) => root = Some(lossy(name)),
                None => return Err(Said::about_line(&said::NO_VALUE, format!("`{ROOT_FLAG}` has no name after it"))),
            }
        } else if arg == EXPERIENCE_FLAG {
            if experience.is_some() {
                return Err(twice(EXPERIENCE_FLAG));
            }
            match rest.next().filter(|id| !is_flag(id)) {
                Some(id) => experience = Some(lossy(id)),
                None => return Err(Said::about_line(&said::NO_VALUE, format!("`{EXPERIENCE_FLAG}` has no id after it"))),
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
            return Err(Said::about_line(&said::UNKNOWN_FLAG, format!("`{}` is not a flag of `nux build`", lossy(arg))));
        } else if folder.is_none() {
            folder = Some(PathBuf::from(arg));
        } else if out.is_none() {
            out = Some(PathBuf::from(arg));
        } else {
            let message = format!("`{}` is written after the folder and the folder it writes into", lossy(arg));
            return Err(Said::about_line(&said::EXTRA_ARGUMENT, message));
        }
    }
    let platform = resolve_cli_platform(standalone_flag, platform_flag)?;
    let Some(folder) = folder else {
        return Err(Said::about_line(&said::NO_FOLDER, "no folder is named".to_string()));
    };
    let Some(out) = out else {
        return Err(Said::about_line(&said::NO_OUT, "no folder to write into follows the folder".to_string()));
    };
    // Empty text names no folder: written into, it would be the folder
    // `nux` runs from.
    if out.as_os_str().is_empty() {
        return Err(Said::about_line(&said::NO_OUT, "the folder to write into is empty text".to_string()));
    }
    Ok(Asked {
        folder,
        out,
        json,
        root,
        experience,
        format,
        platform,
        bundle_id,
        version,
        created_at,
        expires_at,
        expires_in_secs,
        shader_target: shader_target.unwrap_or(RstbTargetProfile::All),
        recordings,
        web_dom,
        archive,
        sign_key,
        key_id,
        signed_at,
        libs,
    })
}
