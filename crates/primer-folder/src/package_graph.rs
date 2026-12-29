//! Host-agnostic transitive package graph resolver, host-contract validator,
//! and deterministic content-digest builder for first-class Primer `[lib]`
//! packages.
//!
//! Nothing here reads a disk, network, or environment: hosts (`nux-cli` on
//! disk, `nuxie-experience-authority` over repository snapshots / workspace
//! stdlib registries) supply a [`PackageResolver`] implementation.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};

use primer_compile::{Asset, AssetKind, ExternalModule, ExternalPackages, package_asset_path};
use sha2::{Digest, Sha256};

use crate::project_config::{
    DependencySpec, ProjectKind, parse_project_config, semver_matches,
};

/// Maximum distinct transitive packages permitted in a single resolved graph.
pub const MAX_RESOLVED_PACKAGES: usize = 128;

/// Maximum transitive dependency nesting depth permitted in a single graph.
pub const MAX_DEPENDENCY_DEPTH: usize = 32;

/// Maximum `.pr` source files permitted inside a single `[lib]` package.
pub const MAX_PACKAGE_FILES: usize = 512;

/// One resolved, content-addressed `[lib]` package recorded in `nux.bundle.v2`'s
/// `packageLock[]` array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedPackage {
    /// Canonical package name from `[lib].name` (for example `"panelkit"` or
    /// `"workspace/drafts"`).
    pub name: String,
    /// Declared SemVer 2.0.0 version from `[lib].version`.
    pub version: String,
    /// Optional host contract from `[lib].host` (`None` = portable pure library).
    pub host: Option<String>,
    /// Deterministic lowercase 64-hex SHA-256 digest of `nux.toml` + sorted `.pr` files.
    pub sha256: String,
    /// Sorted direct dependency package names declared by this package.
    pub dependencies: Vec<String>,
}

/// One non-`.pr` binary asset file inside a [`PackageSnapshot`] (font, image,
/// video, audio, 3D model, script, shader).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageAsset {
    /// Normalized relative path inside the package directory (e.g. `"fonts/Inter.ttf"`).
    pub path: String,
    pub kind: AssetKind,
    pub bytes: u64,
    /// Optional content SHA-256 hex digest included in the package digest when present.
    pub sha256: Option<String>,
}

/// A `[lib]` package's loaded contents supplied by a [`PackageResolver`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageSnapshot {
    /// Host-defined canonical identifier for this package directory (for
    /// example canonical filesystem path or normalized snapshot directory),
    /// passed back as `requester_id` when resolving its transitive dependencies.
    pub canonical_id: String,
    /// Raw UTF-8 text of the package's `nux.toml` manifest.
    pub manifest_toml: String,
    /// All `.pr` source files under the package directory as `(rel_path_with_pr, text)`
    /// (for example `("main.pr", "...")`, `("src/easing.pr", "...")`).
    pub files: Vec<(String, String)>,
    /// Optional non-`.pr` binary assets under the package directory (fonts,
    /// logos, pictures, etc.), exposed to the compiler under canonical keys
    /// `@pkg/<package>/<rel_path>`.
    pub assets: Vec<PackageAsset>,
}

/// Owned representation of a resolved package-scoped binary asset inside a
/// [`ResolvedPackageGraph`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedExternalAsset {
    /// Canonical compiler asset key (`@pkg/<package>/<rel_path>`).
    pub canonical_path: String,
    /// Owning package name from `[lib].name`.
    pub package: String,
    /// Normalized relative path inside the package directory.
    pub rel_path: String,
    pub kind: AssetKind,
    pub bytes: u64,
}

/// Host-supplied locator for resolving `[dependencies]` entries.
pub trait PackageResolver {
    /// Resolves `package_name` (declared via `spec`) as requested by the package
    /// or root app identified by `requester_id`.
    fn resolve(
        &mut self,
        requester_id: &str,
        package_name: &str,
        spec: &DependencySpec,
    ) -> Result<PackageSnapshot, String>;
}

/// Owned representation of a [`ExternalModule`] inside a [`ResolvedPackageGraph`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedExternalModule {
    pub specifier: String,
    pub aliases: Vec<String>,
    pub package: String,
    pub internal_path: String,
    pub public: bool,
    pub text: String,
}

/// Failure raised while resolving a Primer package dependency graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageGraphError {
    /// Underlying host resolution failure (missing directory, I/O, missing `nux.toml`).
    Resolve { package: String, message: String },
    /// Dependency `nux.toml` failed schema parsing or is not a `[lib]` manifest.
    InvalidManifest { package: String, message: String },
    /// Dependency `[lib].name` did not match the declared dependency name.
    NameMismatch { expected: String, actual: String },
    /// Dependency `[lib].version` failed the requester's SemVer requirement.
    VersionMismatch {
        package: String,
        required: String,
        actual: String,
    },
    /// Dependency content digest did not match the pinned `sha256`.
    Sha256Mismatch {
        package: String,
        expected: String,
        actual: String,
    },
    /// Dependency `[lib].host` is incompatible with the consuming project's `host`.
    HostMismatch {
        package: String,
        package_host: String,
        consumer_host: Option<String>,
    },
    /// Dependency cycle (`a -> b -> a`).
    Cycle(Vec<String>),
    /// Same package resolved to conflicting versions or content digests along two DAG edges.
    DiamondConflict {
        package: String,
        first_version: String,
        first_sha256: String,
        second_version: String,
        second_sha256: String,
    },
    /// `[exports]` referenced a `.pr` file missing from the package, or a file path was invalid.
    InvalidPackageFile { package: String, message: String },
    /// Two packages expose the same public module specifier (for example `acme` + `ui.pr` vs `acme/ui` + `main.pr`).
    DuplicatePublicSpecifier {
        specifier: String,
        first_package: String,
        second_package: String,
    },
    /// Two packages produce the same canonical `@pkg/<package>/<rel_path>` asset key
    /// (for example `kit` + `sub/x.png` vs `kit/sub` + `x.png`).
    DuplicateAssetKey {
        canonical_path: String,
        first_package: String,
        second_package: String,
    },
    /// Hard graph count, depth, or file limit exceeded.
    LimitExceeded(String),
}

impl fmt::Display for PackageGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Resolve { package, message } => {
                write!(f, "failed to resolve dependency `{package}`: {message}")
            }
            Self::InvalidManifest { package, message } => {
                write!(f, "invalid manifest for dependency `{package}`: {message}")
            }
            Self::NameMismatch { expected, actual } => {
                write!(
                    f,
                    "dependency declared as `{expected}`, but its `[lib].name` is `{actual}`"
                )
            }
            Self::VersionMismatch {
                package,
                required,
                actual,
            } => write!(
                f,
                "dependency `{package}` has version `{actual}`, which does not satisfy `{required}`"
            ),
            Self::Sha256Mismatch {
                package,
                expected,
                actual,
            } => write!(
                f,
                "dependency `{package}` digest `{actual}` does not match pinned sha256 `{expected}`"
            ),
            Self::HostMismatch {
                package,
                package_host,
                consumer_host,
            } => match consumer_host {
                Some(actual) => write!(
                    f,
                    "dependency `{package}` requires host `{package_host}`, which is incompatible with project host `{actual}`"
                ),
                None => write!(
                    f,
                    "dependency `{package}` requires host `{package_host}`, but this project declares no `host` contract"
                ),
            },
            Self::Cycle(chain) => {
                write!(f, "dependency cycle detected: {}", chain.join(" -> "))
            }
            Self::DiamondConflict {
                package,
                first_version,
                first_sha256,
                second_version,
                second_sha256,
            } => write!(
                f,
                "diamond dependency conflict for `{package}`: resolved to both `{first_version}` ({first_sha256}) and `{second_version}` ({second_sha256})"
            ),
            Self::InvalidPackageFile { package, message } => {
                write!(f, "invalid package `{package}`: {message}")
            }
            Self::DuplicatePublicSpecifier {
                specifier,
                first_package,
                second_package,
            } => write!(
                f,
                "ambiguous public module specifier `{specifier}` exported by both `{first_package}` and `{second_package}`"
            ),
            Self::DuplicateAssetKey {
                canonical_path,
                first_package,
                second_package,
            } => write!(
                f,
                "ambiguous canonical package asset key `{canonical_path}` produced by both `{first_package}` and `{second_package}`"
            ),
            Self::LimitExceeded(message) => write!(f, "package graph limit exceeded: {message}"),
        }
    }
}

/// Resolved, cycle-free, host-verified package graph ready for compilation and
/// `nux.bundle.v2` `packageLock` emission.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedPackageGraph {
    /// Sorted lock metadata for every transitive `[lib]` package in the graph.
    pub packages: Vec<LockedPackage>,
    /// Sorted package names reserving `<pkg>` and `<pkg>/*` against local app files.
    pub prefixes: Vec<String>,
    /// Canonical external modules (both public exports and package-private modules).
    pub modules: Vec<OwnedExternalModule>,
    /// Canonical package-scoped binary assets (`@pkg/<package>/<rel_path>`).
    pub assets: Vec<OwnedExternalAsset>,
    /// Per-importer direct dependency allowlists (`""` for the root app).
    pub direct_dependencies: Vec<(String, Vec<String>)>,
}

/// Borrowed view holding slice buffers that feed [`ExternalPackages`].
pub struct BorrowedExternalPackages<'a> {
    prefixes: Vec<&'a str>,
    alias_slices: Vec<Vec<&'a str>>,
    dep_slices: Vec<(&'a str, Vec<&'a str>)>,
    modules: Vec<ExternalModule<'a>>,
    assets: Vec<Asset<'a>>,
    direct_dependencies: Vec<(&'a str, &'a [&'a str])>,
}

/// Two-phase helper so callers can obtain a borrow-clean [`ExternalPackages`]
/// referencing a [`ResolvedPackageGraph`] without extra allocations inside the
/// compiler.
pub struct ExternalPackageBuffers<'a> {
    prefixes: Vec<&'a str>,
    alias_vecs: Vec<Vec<&'a str>>,
    dep_vecs: Vec<(&'a str, Vec<&'a str>)>,
}

impl<'a> ExternalPackageBuffers<'a> {
    /// Builds final borrowed [`ExternalPackages`] referencing `self` and `graph`.
    pub fn build(&'a self, graph: &'a ResolvedPackageGraph) -> BorrowedExternalPackages<'a> {
        let mut modules = Vec::with_capacity(graph.modules.len());
        for (idx, module) in graph.modules.iter().enumerate() {
            let aliases = self
                .alias_vecs
                .get(idx)
                .map_or(&[][..], Vec::as_slice);
            modules.push(ExternalModule {
                specifier: module.specifier.as_str(),
                aliases,
                package: module.package.as_str(),
                internal_path: module.internal_path.as_str(),
                public: module.public,
                text: module.text.as_str(),
            });
        }
        let mut assets = Vec::with_capacity(graph.assets.len());
        for asset in &graph.assets {
            assets.push(Asset {
                path: asset.canonical_path.as_str(),
                kind: asset.kind,
                bytes: asset.bytes,
            });
        }
        let mut direct_dependencies = Vec::with_capacity(self.dep_vecs.len());
        for (importer, deps) in &self.dep_vecs {
            direct_dependencies.push((*importer, deps.as_slice()));
        }
        BorrowedExternalPackages {
            prefixes: self.prefixes.clone(),
            alias_slices: Vec::new(),
            dep_slices: Vec::new(),
            modules,
            assets,
            direct_dependencies,
        }
    }
}

impl<'a> BorrowedExternalPackages<'a> {
    /// Returns the compiler-ready [`ExternalPackages`] slice view.
    pub fn as_external_packages(&'a self) -> ExternalPackages<'a> {
        let _ = (&self.alias_slices, &self.dep_slices);
        ExternalPackages {
            prefixes: &self.prefixes,
            modules: &[],
            package_modules: &self.modules,
            direct_dependencies: &self.direct_dependencies,
            assets: &self.assets,
        }
    }
}

impl ResolvedPackageGraph {
    /// Allocates lightweight borrowed slice buffers for [`ExternalPackageBuffers::build`].
    pub fn buffers(&self) -> ExternalPackageBuffers<'_> {
        let prefixes = self.prefixes.iter().map(String::as_str).collect();
        let alias_vecs = self
            .modules
            .iter()
            .map(|m| m.aliases.iter().map(String::as_str).collect())
            .collect();
        let dep_vecs = self
            .direct_dependencies
            .iter()
            .map(|(imp, deps)| (imp.as_str(), deps.iter().map(String::as_str).collect()))
            .collect();
        ExternalPackageBuffers {
            prefixes,
            alias_vecs,
            dep_vecs,
        }
    }
}

/// Computes the deterministic domain-separated SHA-256 hex digest of a `[lib]`
/// package over its `nux.toml` text and sorted normalized `.pr` source files.
pub fn compute_package_sha256(manifest_toml: &str, sorted_files: &[(String, String)]) -> String {
    compute_package_sha256_with_assets(manifest_toml, sorted_files, &[])
}

/// Like [`compute_package_sha256`], incorporating sorted normalized binary
/// [`PackageAsset`] entries when present (identical to [`compute_package_sha256`]
/// when `sorted_assets` is empty).
pub fn compute_package_sha256_with_assets(
    manifest_toml: &str,
    sorted_files: &[(String, String)],
    sorted_assets: &[PackageAsset],
) -> String {
    let mut hash = Sha256::new();
    hash.update(b"nux.package.v1\0");
    hash.update(b"nux.toml\0");
    hash.update(manifest_toml.len().to_string().as_bytes());
    hash.update([0]);
    hash.update(manifest_toml.as_bytes());
    for (path, text) in sorted_files {
        hash.update(path.as_bytes());
        hash.update([0]);
        hash.update(text.len().to_string().as_bytes());
        hash.update([0]);
        hash.update(text.as_bytes());
    }
    if !sorted_assets.is_empty() {
        hash.update(b"nux.package.assets.v1\0");
        for asset in sorted_assets {
            hash.update(asset.path.as_bytes());
            hash.update([0]);
            hash.update(asset.bytes.to_string().as_bytes());
            hash.update([0]);
            if let Some(digest) = &asset.sha256 {
                hash.update(digest.as_bytes());
            }
            hash.update([0]);
        }
    }
    let mut hex = String::with_capacity(64);
    for byte in hash.finalize() {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Normalizes a relative non-`.pr` asset path inside a package snapshot,
/// rejecting empty paths, leading `/`, backslashes, NUL bytes, and `..`.
fn normalize_package_asset_path(raw: &str) -> Result<String, String> {
    if raw.is_empty() || raw.contains('\0') || raw.contains('\\') || raw.starts_with('/') {
        return Err(format!("invalid package asset path `{raw}`"));
    }
    let mut parts: Vec<&str> = Vec::new();
    for segment in raw.split('/') {
        match segment {
            "" | "." => continue,
            ".." => return Err(format!("package asset path `{raw}` must not contain `..`")),
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if joined.is_empty() {
        return Err(format!("invalid package asset path `{raw}`"));
    }
    Ok(joined)
}

/// Normalizes a relative `.pr` file path inside a package snapshot, rejecting
/// empty paths, leading `/`, backslashes, NUL bytes, `..`, and non-`.pr` files.
fn normalize_package_pr_path(raw: &str) -> Result<String, String> {
    if raw.is_empty() || raw.contains('\0') || raw.contains('\\') || raw.starts_with('/') {
        return Err(format!("invalid package source path `{raw}`"));
    }
    let mut parts: Vec<&str> = Vec::new();
    for segment in raw.split('/') {
        match segment {
            "" | "." => continue,
            ".." => return Err(format!("package source path `{raw}` must not contain `..`")),
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if joined.is_empty() || !joined.ends_with(crate::SOURCE) {
        return Err(format!("package source path `{raw}` must end with `{}`", crate::SOURCE));
    }
    Ok(joined)
}

struct ResolvedNode {
    locked: LockedPackage,
    modules: Vec<OwnedExternalModule>,
    assets: Vec<OwnedExternalAsset>,
}

/// Resolves all direct and transitive `[dependencies]` for a root project,
/// verifying `[lib]` manifests, `[lib].name` identity, SemVer constraints,
/// optional `sha256` pins, host-contract compatibility, DAG acyclicity,
/// diamond consistency, and `[exports]` public/private module visibility.
pub fn resolve_package_graph(
    root_id: &str,
    root_host: Option<&str>,
    root_dependencies: &BTreeMap<String, DependencySpec>,
    resolver: &mut dyn PackageResolver,
) -> Result<ResolvedPackageGraph, PackageGraphError> {
    if root_dependencies.is_empty() {
        return Ok(ResolvedPackageGraph::default());
    }

    let mut resolved: BTreeMap<String, ResolvedNode> = BTreeMap::new();
    let mut visited_locations: BTreeSet<(String, String)> = BTreeSet::new();
    let mut seen_packages: BTreeSet<String> = BTreeSet::new();
    let mut visiting: Vec<String> = Vec::new();
    let mut direct_deps: BTreeMap<String, Vec<String>> = BTreeMap::new();

    let root_direct: Vec<String> = root_dependencies.keys().cloned().collect();
    direct_deps.insert(String::new(), root_direct);

    for (pkg_name, spec) in root_dependencies {
        visit_dependency(
            root_id,
            root_host,
            pkg_name,
            spec,
            0,
            resolver,
            &mut visiting,
            &mut seen_packages,
            &mut visited_locations,
            &mut resolved,
            &mut direct_deps,
        )?;
    }

    let mut packages = Vec::with_capacity(resolved.len());
    let mut prefixes = Vec::with_capacity(resolved.len());
    let mut modules = Vec::new();
    let mut assets = Vec::new();
    let mut public_owners: BTreeMap<String, String> = BTreeMap::new();
    let mut asset_owners: BTreeMap<String, String> = BTreeMap::new();
    for (name, node) in resolved {
        prefixes.push(name);
        packages.push(node.locked);
        for module in &node.modules {
            if !module.public {
                continue;
            }
            for spec in std::iter::once(module.specifier.as_str())
                .chain(module.aliases.iter().map(String::as_str))
            {
                if let Some(first_pkg) = public_owners.get(spec) {
                    return Err(PackageGraphError::DuplicatePublicSpecifier {
                        specifier: spec.to_owned(),
                        first_package: first_pkg.clone(),
                        second_package: module.package.clone(),
                    });
                }
                public_owners.insert(spec.to_owned(), module.package.clone());
            }
        }
        for asset in &node.assets {
            if let Some(first_pkg) = asset_owners.get(&asset.canonical_path)
                && first_pkg != &asset.package
            {
                return Err(PackageGraphError::DuplicateAssetKey {
                    canonical_path: asset.canonical_path.clone(),
                    first_package: first_pkg.clone(),
                    second_package: asset.package.clone(),
                });
            }
            asset_owners.insert(asset.canonical_path.clone(), asset.package.clone());
        }
        modules.extend(node.modules);
        assets.extend(node.assets);
    }
    // Validate maximum dependency path length across the full completed DAG
    // (including paths that reused previously visited canonical locations).
    fn max_descendant_depth(
        pkg: &str,
        direct_deps: &BTreeMap<String, Vec<String>>,
        memo: &mut BTreeMap<String, usize>,
    ) -> usize {
        if let Some(&cached) = memo.get(pkg) {
            return cached;
        }
        let depth = direct_deps
            .get(pkg)
            .map(|children| {
                children
                    .iter()
                    .map(|child| 1usize.saturating_add(max_descendant_depth(child, direct_deps, memo)))
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        memo.insert(pkg.to_owned(), depth);
        depth
    }
    let mut depth_memo: BTreeMap<String, usize> = BTreeMap::new();
    for root_pkg in root_dependencies.keys() {
        let longest = max_descendant_depth(root_pkg, &direct_deps, &mut depth_memo);
        if longest >= MAX_DEPENDENCY_DEPTH {
            return Err(PackageGraphError::LimitExceeded(format!(
                "dependency nesting exceeds maximum depth of {MAX_DEPENDENCY_DEPTH}"
            )));
        }
    }

    let direct_dependencies = direct_deps.into_iter().collect();

    Ok(ResolvedPackageGraph {
        packages,
        prefixes,
        modules,
        assets,
        direct_dependencies,
    })
}

#[allow(clippy::too_many_arguments)]
fn visit_dependency(
    requester_id: &str,
    root_host: Option<&str>,
    pkg_name: &str,
    spec: &DependencySpec,
    depth: usize,
    resolver: &mut dyn PackageResolver,
    visiting: &mut Vec<String>,
    seen_packages: &mut BTreeSet<String>,
    visited_locations: &mut BTreeSet<(String, String)>,
    resolved: &mut BTreeMap<String, ResolvedNode>,
    direct_deps: &mut BTreeMap<String, Vec<String>>,
) -> Result<(), PackageGraphError> {
    if depth >= MAX_DEPENDENCY_DEPTH {
        return Err(PackageGraphError::LimitExceeded(format!(
            "dependency nesting exceeds maximum depth of {MAX_DEPENDENCY_DEPTH}"
        )));
    }
    if let Some(pos) = visiting.iter().position(|name| name == pkg_name) {
        let mut chain: Vec<String> = visiting
            .get(pos..)
            .unwrap_or(&[])
            .to_vec();
        chain.push(pkg_name.to_owned());
        return Err(PackageGraphError::Cycle(chain));
    }

    let snapshot = resolver
        .resolve(requester_id, pkg_name, spec)
        .map_err(|message| PackageGraphError::Resolve {
            package: pkg_name.to_owned(),
            message,
        })?;

    let cfg = parse_project_config(&snapshot.manifest_toml).map_err(|message| {
        PackageGraphError::InvalidManifest {
            package: pkg_name.to_owned(),
            message,
        }
    })?;
    if cfg.kind != ProjectKind::Lib {
        return Err(PackageGraphError::InvalidManifest {
            package: pkg_name.to_owned(),
            message: "dependency `nux.toml` must declare a `[lib]` section, not `[app]`".to_owned(),
        });
    }
    let actual_name = cfg.name.clone().ok_or_else(|| PackageGraphError::InvalidManifest {
        package: pkg_name.to_owned(),
        message: "`[lib]` is missing required `name`".to_owned(),
    })?;
    if actual_name != pkg_name {
        return Err(PackageGraphError::NameMismatch {
            expected: pkg_name.to_owned(),
            actual: actual_name,
        });
    }
    let actual_version =
        cfg.package_version
            .clone()
            .ok_or_else(|| PackageGraphError::InvalidManifest {
                package: pkg_name.to_owned(),
                message: "`[lib]` is missing required `version`".to_owned(),
            })?;

    if let Some(required) = &spec.version
        && !semver_matches(&actual_version, required)
    {
        return Err(PackageGraphError::VersionMismatch {
            package: pkg_name.to_owned(),
            required: required.clone(),
            actual: actual_version,
        });
    }

    if let Some(pkg_host) = &cfg.host
        && root_host != Some(pkg_host.as_str())
    {
        return Err(PackageGraphError::HostMismatch {
            package: pkg_name.to_owned(),
            package_host: pkg_host.clone(),
            consumer_host: root_host.map(str::to_owned),
        });
    }

    if snapshot.files.len() > MAX_PACKAGE_FILES {
        return Err(PackageGraphError::LimitExceeded(format!(
            "package `{pkg_name}` contains {} files, exceeding limit of {MAX_PACKAGE_FILES}",
            snapshot.files.len()
        )));
    }
    let mut normalized_files: BTreeMap<String, String> = BTreeMap::new();
    for (raw_path, text) in &snapshot.files {
        let norm = normalize_package_pr_path(raw_path).map_err(|message| {
            PackageGraphError::InvalidPackageFile {
                package: pkg_name.to_owned(),
                message,
            }
        })?;
        if normalized_files.insert(norm.clone(), text.clone()).is_some() {
            return Err(PackageGraphError::InvalidPackageFile {
                package: pkg_name.to_owned(),
                message: format!("duplicate `.pr` source file `{norm}`"),
            });
        }
    }
    let sorted_files: Vec<(String, String)> = normalized_files.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut normalized_assets: BTreeMap<String, PackageAsset> = BTreeMap::new();
    for asset in &snapshot.assets {
        let norm = normalize_package_asset_path(&asset.path).map_err(|message| {
            PackageGraphError::InvalidPackageFile {
                package: pkg_name.to_owned(),
                message,
            }
        })?;
        if normalized_assets
            .insert(
                norm.clone(),
                PackageAsset {
                    path: norm.clone(),
                    kind: asset.kind,
                    bytes: asset.bytes,
                    sha256: asset.sha256.clone(),
                },
            )
            .is_some()
        {
            return Err(PackageGraphError::InvalidPackageFile {
                package: pkg_name.to_owned(),
                message: format!("duplicate asset file `{norm}`"),
            });
        }
    }
    let sorted_assets: Vec<PackageAsset> = normalized_assets.values().cloned().collect();
    let sha256 = compute_package_sha256_with_assets(&snapshot.manifest_toml, &sorted_files, &sorted_assets);

    if let Some(expected_sha) = &spec.sha256
        && expected_sha != &sha256
    {
        return Err(PackageGraphError::Sha256Mismatch {
            package: pkg_name.to_owned(),
            expected: expected_sha.clone(),
            actual: sha256,
        });
    }

    // Diamond deduplication / conflict detection.
    let already_resolved = if let Some(existing) = resolved.get(pkg_name) {
        if existing.locked.version != actual_version || existing.locked.sha256 != sha256 {
            return Err(PackageGraphError::DiamondConflict {
                package: pkg_name.to_owned(),
                first_version: existing.locked.version.clone(),
                first_sha256: existing.locked.sha256.clone(),
                second_version: actual_version,
                second_sha256: sha256,
            });
        }
        // Only short-circuit when the exact same canonical location was already
        // resolved; distinct locations with identical package bytes may still
        // resolve relative child dependencies to conflicting targets.
        if visited_locations.contains(&(pkg_name.to_owned(), snapshot.canonical_id.clone())) {
            return Ok(());
        }
        true
    } else {
        false
    };

    if !already_resolved {
        if !seen_packages.contains(pkg_name) && seen_packages.len() >= MAX_RESOLVED_PACKAGES {
            return Err(PackageGraphError::LimitExceeded(format!(
                "resolved package graph exceeds maximum of {MAX_RESOLVED_PACKAGES} packages"
            )));
        }
        seen_packages.insert(pkg_name.to_owned());
    }
    visited_locations.insert((pkg_name.to_owned(), snapshot.canonical_id.clone()));

    // Build public/private module table from `[exports]` (or implicit exports when omitted).
    let modules = if already_resolved {
        Vec::new()
    } else {
        build_package_modules(
            pkg_name,
            cfg.root.as_deref(),
            cfg.exports.as_ref(),
            &normalized_files,
        )?
    };

    // Resolve transitive dependencies recursively (including for distinct-location
    // copies so relative dependency conflicts are caught).
    visiting.push(pkg_name.to_owned());
    let dep_names: Vec<String> = cfg.dependencies.keys().cloned().collect();
    if !already_resolved {
        direct_deps.insert(pkg_name.to_owned(), dep_names.clone());
    }
    for (child_name, child_spec) in &cfg.dependencies {
        visit_dependency(
            &snapshot.canonical_id,
            root_host,
            child_name,
            child_spec,
            depth.saturating_add(1),
            resolver,
            visiting,
            seen_packages,
            visited_locations,
            resolved,
            direct_deps,
        )?;
    }
    visiting.pop();

    if !already_resolved {
        let external_assets: Vec<OwnedExternalAsset> = sorted_assets
            .into_iter()
            .map(|asset| OwnedExternalAsset {
                canonical_path: package_asset_path(pkg_name, &asset.path),
                package: pkg_name.to_owned(),
                rel_path: asset.path,
                kind: asset.kind,
                bytes: asset.bytes,
            })
            .collect();
        resolved.insert(
            pkg_name.to_owned(),
            ResolvedNode {
                locked: LockedPackage {
                    name: pkg_name.to_owned(),
                    version: actual_version,
                    host: cfg.host,
                    sha256,
                    dependencies: dep_names,
                },
                modules,
                assets: external_assets,
            },
        );
    }
    Ok(())
}

fn build_package_modules(
    pkg_name: &str,
    root_override: Option<&str>,
    exports: Option<&BTreeMap<String, String>>,
    files: &BTreeMap<String, String>,
) -> Result<Vec<OwnedExternalModule>, PackageGraphError> {
    let mut public_specs_by_file: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut seen_public_specs: BTreeSet<String> = BTreeSet::new();

    if let Some(exports) = exports {
        for (subpath, rel_pr) in exports {
            if !files.contains_key(rel_pr) {
                return Err(PackageGraphError::InvalidPackageFile {
                    package: pkg_name.to_owned(),
                    message: format!(
                        "`[exports]` entry `{subpath}` targets `{rel_pr}`, which does not exist in package `{pkg_name}`"
                    ),
                });
            }
            let spec = if subpath == "." {
                pkg_name.to_owned()
            } else {
                format!("{pkg_name}/{subpath}")
            };
            if !seen_public_specs.insert(spec.clone()) {
                return Err(PackageGraphError::InvalidPackageFile {
                    package: pkg_name.to_owned(),
                    message: format!("duplicate exported module specifier `{spec}`"),
                });
            }
            public_specs_by_file
                .entry(rel_pr.clone())
                .or_default()
                .push(spec);
        }
    } else {
        let root_stem = root_override.unwrap_or(crate::ROOT);
        for rel_pr in files.keys() {
            let stem = rel_pr.strip_suffix(crate::SOURCE).unwrap_or(rel_pr);
            let entry = public_specs_by_file.entry(rel_pr.clone()).or_default();
            if stem == root_stem {
                // Make bare package root specifier primary (`"workspace/drafts"`),
                // with `"workspace/drafts/main"` as a secondary alias.
                entry.push(pkg_name.to_owned());
                entry.push(format!("{pkg_name}/{stem}"));
            } else {
                entry.push(format!("{pkg_name}/{stem}"));
            }
        }
    }

    let mut out = Vec::with_capacity(files.len());
    for (rel_pr, text) in files {
        let internal_path = rel_pr
            .strip_suffix(crate::SOURCE)
            .unwrap_or(rel_pr)
            .to_owned();
        if let Some(specs) = public_specs_by_file.get(rel_pr)
            && let Some((primary, rest)) = specs.split_first()
        {
            out.push(OwnedExternalModule {
                specifier: primary.clone(),
                aliases: rest.to_vec(),
                package: pkg_name.to_owned(),
                internal_path,
                public: true,
                text: text.clone(),
            });
        } else {
            out.push(OwnedExternalModule {
                specifier: format!("{pkg_name}/{internal_path}"),
                aliases: Vec::new(),
                package: pkg_name.to_owned(),
                internal_path,
                public: false,
                text: text.clone(),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    struct MemoryResolver {
        packages: BTreeMap<String, PackageSnapshot>,
    }

    impl MemoryResolver {
        fn new() -> Self {
            Self {
                packages: BTreeMap::new(),
            }
        }

        fn insert(&mut self, id: &str, manifest_toml: &str, files: &[(&str, &str)]) {
            self.packages.insert(
                id.to_owned(),
                PackageSnapshot {
                    canonical_id: id.to_owned(),
                    manifest_toml: manifest_toml.to_owned(),
                    files: files
                        .iter()
                        .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
                        .collect(),
                    assets: Vec::new(),
                },
            );
        }
    }

    impl PackageResolver for MemoryResolver {
        fn resolve(
            &mut self,
            _requester_id: &str,
            package_name: &str,
            spec: &DependencySpec,
        ) -> Result<PackageSnapshot, String> {
            let key = spec.path.as_deref().unwrap_or(package_name);
            self.packages
                .get(key)
                .or_else(|| self.packages.get(package_name))
                .cloned()
                .ok_or_else(|| format!("package `{package_name}` not found"))
        }
    }

    #[test]
    fn resolves_transitive_dag_with_exports_host_contracts_and_sha_pins() {
        let mut mem = MemoryResolver::new();
        let math_toml = "[lib]\nname = \"acme/math\"\nversion = \"1.2.3\"\n";
        let math_files = [("main.pr", "export fn double(n: number): number = n * 2\n")];
        let math_sha = compute_package_sha256(
            math_toml,
            &[("main.pr".to_owned(), math_files[0].1.to_owned())],
        );
        mem.insert("acme/math", math_toml, &math_files);

        let ui_toml = format!(
            "[lib]\nname = \"workspace/ui\"\nversion = \"1.0.0\"\nhost = \"nuxie/workspace@1\"\n\
             [dependencies]\n\"acme/math\" = {{ version = \"^1.2.0\", sha256 = \"{math_sha}\" }}\n\
             [exports]\n\".\" = \"main.pr\"\n"
        );
        mem.insert(
            "workspace/ui",
            &ui_toml,
            &[
                (
                    "main.pr",
                    "use helper from \"./internal\"\nexport use double from \"acme/math\"\nexport fn badge(n: number): number = helper(n)\n",
                ),
                ("internal.pr", "fn helper(n: number): number = n + 1\n"),
            ],
        );

        let mut root_deps = BTreeMap::new();
        root_deps.insert(
            "workspace/ui".to_owned(),
            DependencySpec {
                path: Some("workspace/ui".to_owned()),
                version: Some("^1.0.0".to_owned()),
                sha256: None,
            },
        );

        let graph = resolve_package_graph(
            "<root>",
            Some("nuxie/workspace@1"),
            &root_deps,
            &mut mem,
        )
        .expect("graph resolves cleanly");

        assert_eq!(graph.packages.len(), 2);
        assert_eq!(graph.packages[0].name, "acme/math");
        assert_eq!(graph.packages[0].version, "1.2.3");
        assert_eq!(graph.packages[0].host, None);
        assert_eq!(graph.packages[0].sha256, math_sha);
        assert_eq!(graph.packages[1].name, "workspace/ui");
        assert_eq!(graph.packages[1].host.as_deref(), Some("nuxie/workspace@1"));
        assert_eq!(graph.packages[1].dependencies, vec!["acme/math".to_owned()]);

        // `workspace/ui/internal.pr` is package-private; `main.pr` is public as `"workspace/ui"`.
        let ui_main = graph
            .modules
            .iter()
            .find(|m| m.package == "workspace/ui" && m.internal_path == "main")
            .unwrap();
        assert!(ui_main.public);
        assert_eq!(ui_main.specifier, "workspace/ui");
        let ui_internal = graph
            .modules
            .iter()
            .find(|m| m.package == "workspace/ui" && m.internal_path == "internal")
            .unwrap();
        assert!(!ui_internal.public);
    }

    #[test]
    fn rejects_cycles_host_mismatches_version_mismatches_and_diamond_conflicts() {
        // 1. Cycle: a -> b -> a
        let mut cyc = MemoryResolver::new();
        cyc.insert(
            "a",
            "[lib]\nname = \"a\"\nversion = \"1.0.0\"\n[dependencies]\nb = \"^1.0.0\"\n",
            &[("main.pr", "fn fa(): number = 1\n")],
        );
        cyc.insert(
            "b",
            "[lib]\nname = \"b\"\nversion = \"1.0.0\"\n[dependencies]\na = \"^1.0.0\"\n",
            &[("main.pr", "fn fb(): number = 2\n")],
        );
        let mut deps = BTreeMap::new();
        deps.insert(
            "a".to_owned(),
            DependencySpec { path: None, version: Some("^1.0.0".to_owned()), sha256: None },
        );
        assert!(matches!(
            resolve_package_graph("<root>", None, &deps, &mut cyc),
            Err(PackageGraphError::Cycle(_))
        ));

        // 2. Host contract mismatch
        let mut host_mem = MemoryResolver::new();
        host_mem.insert(
            "workspace/drafts",
            "[lib]\nname = \"workspace/drafts\"\nversion = \"1.0.0\"\nhost = \"nuxie/workspace@1\"\n",
            &[("main.pr", "fn x(): number = 1\n")],
        );
        let mut hdeps = BTreeMap::new();
        hdeps.insert(
            "workspace/drafts".to_owned(),
            DependencySpec { path: None, version: None, sha256: None },
        );
        assert!(matches!(
            resolve_package_graph("<root>", None, &hdeps, &mut host_mem),
            Err(PackageGraphError::HostMismatch { .. })
        ));
        assert!(matches!(
            resolve_package_graph("<root>", Some("nux/device@1"), &hdeps, &mut host_mem),
            Err(PackageGraphError::HostMismatch { .. })
        ));
        assert!(resolve_package_graph("<root>", Some("nuxie/workspace@1"), &hdeps, &mut host_mem).is_ok());

        // 3. Diamond conflict (a -> c_v1, b -> c_v2 with same name "c")
        let mut dia = MemoryResolver::new();
        dia.insert(
            "a",
            "[lib]\nname = \"a\"\nversion = \"1.0.0\"\n[dependencies]\nc = \"./c1\"\n",
            &[("main.pr", "fn fa(): number = 1\n")],
        );
        dia.insert(
            "b",
            "[lib]\nname = \"b\"\nversion = \"1.0.0\"\n[dependencies]\nc = \"./c2\"\n",
            &[("main.pr", "fn fb(): number = 2\n")],
        );
        dia.insert(
            "./c1",
            "[lib]\nname = \"c\"\nversion = \"1.0.0\"\n",
            &[("main.pr", "fn fc(): number = 1\n")],
        );
        dia.insert(
            "./c2",
            "[lib]\nname = \"c\"\nversion = \"2.0.0\"\n",
            &[("main.pr", "fn fc(): number = 2\n")],
        );
        let mut ddeps = BTreeMap::new();
        ddeps.insert("a".to_owned(), DependencySpec { path: Some("a".to_owned()), version: None, sha256: None });
        ddeps.insert("b".to_owned(), DependencySpec { path: Some("b".to_owned()), version: None, sha256: None });
        assert!(matches!(
            resolve_package_graph("<root>", None, &ddeps, &mut dia),
            Err(PackageGraphError::DiamondConflict { .. })
        ));

        // 4. Identical copies of `c` at distinct canonical locations whose relative `d = "../d"`
        //    diverge (`1.0.0` vs `2.0.0`) must still be detected as a DiamondConflict.
        struct ScopedLocationResolver;
        impl PackageResolver for ScopedLocationResolver {
            fn resolve(
                &mut self,
                requester_id: &str,
                pkg_name: &str,
                spec: &DependencySpec,
            ) -> Result<PackageSnapshot, String> {
                match (requester_id, pkg_name, spec.path.as_deref()) {
                    ("<root>", "a", Some("./a")) => Ok(PackageSnapshot {
                        canonical_id: "loc/a".to_owned(),
                        manifest_toml: "[lib]\nname = \"a\"\nversion = \"1.0.0\"\n[dependencies]\nc = \"./c\"\n".to_owned(),
                        files: vec![("main.pr".to_owned(), "export fn fa(): number = 1\n".to_owned())],
                        assets: Vec::new(),
                    }),
                    ("<root>", "b", Some("./b")) => Ok(PackageSnapshot {
                        canonical_id: "loc/b".to_owned(),
                        manifest_toml: "[lib]\nname = \"b\"\nversion = \"1.0.0\"\n[dependencies]\nc = \"./c\"\n".to_owned(),
                        files: vec![("main.pr".to_owned(), "export fn fb(): number = 2\n".to_owned())],
                        assets: Vec::new(),
                    }),
                    ("loc/a", "c", Some("./c")) => Ok(PackageSnapshot {
                        canonical_id: "loc/a/c".to_owned(),
                        manifest_toml: "[lib]\nname = \"c\"\nversion = \"1.0.0\"\n[dependencies]\nd = \"../d\"\n".to_owned(),
                        files: vec![("main.pr".to_owned(), "export fn fc(): number = 3\n".to_owned())],
                        assets: Vec::new(),
                    }),
                    ("loc/b", "c", Some("./c")) => Ok(PackageSnapshot {
                        canonical_id: "loc/b/c".to_owned(),
                        manifest_toml: "[lib]\nname = \"c\"\nversion = \"1.0.0\"\n[dependencies]\nd = \"../d\"\n".to_owned(),
                        files: vec![("main.pr".to_owned(), "export fn fc(): number = 3\n".to_owned())],
                        assets: Vec::new(),
                    }),
                    ("loc/a/c", "d", Some("../d")) => Ok(PackageSnapshot {
                        canonical_id: "loc/a/d".to_owned(),
                        manifest_toml: "[lib]\nname = \"d\"\nversion = \"1.0.0\"\n".to_owned(),
                        files: vec![("main.pr".to_owned(), "export fn fd(): number = 1\n".to_owned())],
                        assets: Vec::new(),
                    }),
                    ("loc/b/c", "d", Some("../d")) => Ok(PackageSnapshot {
                        canonical_id: "loc/b/d".to_owned(),
                        manifest_toml: "[lib]\nname = \"d\"\nversion = \"2.0.0\"\n".to_owned(),
                        files: vec![("main.pr".to_owned(), "export fn fd(): number = 2\n".to_owned())],
                        assets: Vec::new(),
                    }),
                    _ => Err(format!("unexpected resolve ({requester_id}, {pkg_name})")),
                }
            }
        }
        let mut loc_deps = BTreeMap::new();
        loc_deps.insert("a".to_owned(), DependencySpec { path: Some("./a".to_owned()), version: None, sha256: None });
        loc_deps.insert("b".to_owned(), DependencySpec { path: Some("./b".to_owned()), version: None, sha256: None });
        assert!(matches!(
            resolve_package_graph("<root>", None, &loc_deps, &mut ScopedLocationResolver),
            Err(PackageGraphError::DiamondConflict { package, .. }) if package == "d"
        ));

        // 5. Ambiguous public module specifier across packages (`acme` + `ui.pr` vs `acme/ui` + `main.pr`).
        let mut ambig = MemoryResolver::new();
        ambig.insert(
            "acme",
            "[lib]\nname = \"acme\"\nversion = \"1.0.0\"\n",
            &[("ui.pr", "export fn from_acme(): number = 1\n")],
        );
        ambig.insert(
            "acme/ui",
            "[lib]\nname = \"acme/ui\"\nversion = \"1.0.0\"\n",
            &[("main.pr", "export fn from_scoped(): number = 2\n")],
        );
        let mut adeps = BTreeMap::new();
        adeps.insert("acme".to_owned(), DependencySpec { path: None, version: None, sha256: None });
        adeps.insert("acme/ui".to_owned(), DependencySpec { path: None, version: None, sha256: None });
        assert!(matches!(
            resolve_package_graph("<root>", None, &adeps, &mut ambig),
            Err(PackageGraphError::DuplicatePublicSpecifier { specifier, .. }) if specifier == "acme/ui"
        ));

        // 6. Explicitly empty `[exports]` exports zero public modules (does not fall back to implicit exports).
        let mut empty_exp = MemoryResolver::new();
        empty_exp.insert(
            "privatekit",
            "[lib]\nname = \"privatekit\"\nversion = \"1.0.0\"\n[exports]\n",
            &[("main.pr", "export fn hidden(): number = 1\n")],
        );
        let mut edeps = BTreeMap::new();
        edeps.insert("privatekit".to_owned(), DependencySpec { path: None, version: None, sha256: None });
        let resolved_empty = resolve_package_graph("<root>", None, &edeps, &mut empty_exp).expect("empty exports resolves");
        assert!(resolved_empty.modules.iter().all(|m| !m.public));

        // 7. In-progress packages on the recursion stack count toward `MAX_RESOLVED_PACKAGES` (128).
        let mut fanout = MemoryResolver::new();
        let mut parent_toml = String::from("[lib]\nname = \"parent\"\nversion = \"1.0.0\"\n[dependencies]\n");
        for i in 0..MAX_RESOLVED_PACKAGES {
            let leaf = format!("leaf_{i}");
            parent_toml.push_str(&format!("\"{leaf}\" = \"1.0.0\"\n"));
            fanout.insert(
                &leaf,
                &format!("[lib]\nname = \"{leaf}\"\nversion = \"1.0.0\"\n"),
                &[("main.pr", "export fn f(): number = 1\n")],
            );
        }
        fanout.insert("parent", &parent_toml, &[("main.pr", "export fn p(): number = 0\n")]);
        let mut fdeps = BTreeMap::new();
        fdeps.insert("parent".to_owned(), DependencySpec { path: None, version: None, sha256: None });
        assert!(matches!(
            resolve_package_graph("<root>", None, &fdeps, &mut fanout),
            Err(PackageGraphError::LimitExceeded(_))
        ));

        // 8. Dependency depth limit holds even when a deep tail (`a -> b`) was already
        //    visited earlier at depth 0 as a separate root dependency (`c1 -> ... -> c31 -> a -> b`).
        let mut deep = MemoryResolver::new();
        deep.insert("b", "[lib]\nname = \"b\"\nversion = \"1.0.0\"\n", &[("main.pr", "export fn fb(): number = 0\n")]);
        deep.insert(
            "a",
            "[lib]\nname = \"a\"\nversion = \"1.0.0\"\n[dependencies]\nb = \"1.0.0\"\n",
            &[("main.pr", "export fn fa(): number = 1\n")],
        );
        for i in 1..MAX_DEPENDENCY_DEPTH {
            let name = format!("c{i}");
            let next = if i + 1 == MAX_DEPENDENCY_DEPTH {
                "a".to_owned()
            } else {
                format!("c{}", i + 1)
            };
            deep.insert(
                &name,
                &format!("[lib]\nname = \"{name}\"\nversion = \"1.0.0\"\n[dependencies]\n\"{next}\" = \"1.0.0\"\n"),
                &[("main.pr", "export fn fc(): number = 1\n")],
            );
        }
        let mut deep_deps = BTreeMap::new();
        deep_deps.insert("a".to_owned(), DependencySpec { path: None, version: None, sha256: None });
        deep_deps.insert("c1".to_owned(), DependencySpec { path: None, version: None, sha256: None });
        assert!(matches!(
            resolve_package_graph("<root>", None, &deep_deps, &mut deep),
            Err(PackageGraphError::LimitExceeded(_))
        ));
    }

    #[test]
    fn root_brand_manifest_and_package_assets_digest_and_expose_pkg_namespace() {
        let manifest = "[lib]\nname = \"brand/default\"\nversion = \"1.0.0\"\nroot = \"brand\"\n";
        let files = vec![
            ("brand.pr".to_owned(), "export theme\n  primary = #2563EB\n".to_owned()),
            ("components/cta.pr".to_owned(), "export component Cta\n  view\n    text \"Go\"\n".to_owned()),
        ];
        let assets = vec![
            PackageAsset {
                path: "fonts/Brand.ttf".to_owned(),
                kind: primer_compile::AssetKind::Font,
                bytes: 2048,
                sha256: Some("aaaa".to_owned()),
            },
            PackageAsset {
                path: "logos/mark.png".to_owned(),
                kind: primer_compile::AssetKind::Picture { width: 64, height: 64 },
                bytes: 512,
                sha256: Some("bbbb".to_owned()),
            },
        ];

        // Empty assets digest matches legacy `compute_package_sha256` byte-for-byte.
        assert_eq!(
            compute_package_sha256(manifest, &files),
            compute_package_sha256_with_assets(manifest, &files, &[])
        );
        // Non-empty assets change the digest deterministically.
        let with_assets = compute_package_sha256_with_assets(manifest, &files, &assets);
        assert_ne!(with_assets, compute_package_sha256(manifest, &files));

        struct BrandResolver {
            snap: PackageSnapshot,
        }
        impl PackageResolver for BrandResolver {
            fn resolve(
                &mut self,
                _requester_id: &str,
                package_name: &str,
                _spec: &DependencySpec,
            ) -> Result<PackageSnapshot, String> {
                if package_name == "brand/default" {
                    Ok(self.snap.clone())
                } else {
                    Err(format!("unknown package {package_name}"))
                }
            }
        }
        let mut resolver = BrandResolver {
            snap: PackageSnapshot {
                canonical_id: "brand-kits/default".to_owned(),
                manifest_toml: manifest.to_owned(),
                files,
                assets,
            },
        };
        let mut deps = BTreeMap::new();
        deps.insert(
            "brand/default".to_owned(),
            DependencySpec { path: Some("../../brand-kits/default".to_owned()), version: None, sha256: None },
        );
        let graph = resolve_package_graph("<root>", None, &deps, &mut resolver)
            .expect("brand kit graph resolves");
        assert!(
            graph.modules.iter().any(|m| m.specifier == "brand/default" && m.internal_path == "brand" && m.public),
            "bare `brand/default` must map to `brand.pr`: {:?}",
            graph.modules
        );
        assert!(
            graph.modules.iter().any(|m| m.specifier == "brand/default/components/cta" && m.public),
            "subpath `brand/default/components/cta` must be public: {:?}",
            graph.modules
        );
        let buffers = graph.buffers();
        let borrowed = buffers.build(&graph);
        let ext = borrowed.as_external_packages();
        let asset_paths: Vec<&str> = ext.assets.iter().map(|a| a.path).collect();
        assert_eq!(
            asset_paths,
            vec!["@pkg/brand/default/fonts/Brand.ttf", "@pkg/brand/default/logos/mark.png"]
        );

        // Colliding canonical asset keys (`kit` + `sub/x.png` vs `kit/sub` + `x.png`)
        // must fail graph resolution rather than silently picking an owner.
        struct CollideResolver;
        impl PackageResolver for CollideResolver {
            fn resolve(
                &mut self,
                _requester_id: &str,
                package_name: &str,
                _spec: &DependencySpec,
            ) -> Result<PackageSnapshot, String> {
                match package_name {
                    "kit" => Ok(PackageSnapshot {
                        canonical_id: "loc/kit".to_owned(),
                        manifest_toml: "[lib]\nname = \"kit\"\nversion = \"1.0.0\"\n".to_owned(),
                        files: vec![("main.pr".to_owned(), "export fn a(): number = 1\n".to_owned())],
                        assets: vec![PackageAsset {
                            path: "sub/x.png".to_owned(),
                            kind: primer_compile::AssetKind::Picture { width: 16, height: 16 },
                            bytes: 64,
                            sha256: Some("1111".to_owned()),
                        }],
                    }),
                    "kit/sub" => Ok(PackageSnapshot {
                        canonical_id: "loc/kit_sub".to_owned(),
                        manifest_toml: "[lib]\nname = \"kit/sub\"\nversion = \"1.0.0\"\n".to_owned(),
                        files: vec![("main.pr".to_owned(), "export fn b(): number = 2\n".to_owned())],
                        assets: vec![PackageAsset {
                            path: "x.png".to_owned(),
                            kind: primer_compile::AssetKind::Picture { width: 16, height: 16 },
                            bytes: 64,
                            sha256: Some("2222".to_owned()),
                        }],
                    }),
                    _ => Err(format!("unexpected {package_name}")),
                }
            }
        }
        let mut collide_deps = BTreeMap::new();
        collide_deps.insert("kit".to_owned(), DependencySpec { path: Some("./kit".to_owned()), version: None, sha256: None });
        collide_deps.insert("kit/sub".to_owned(), DependencySpec { path: Some("./kit-sub".to_owned()), version: None, sha256: None });
        assert!(matches!(
            resolve_package_graph("<root>", None, &collide_deps, &mut CollideResolver),
            Err(PackageGraphError::DuplicateAssetKey { ref canonical_path, .. })
                if canonical_path == "@pkg/kit/sub/x.png"
        ));
    }
}
