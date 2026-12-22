//! Optional `nux.toml` project manifest parser shared across `nux` CLI and
//! hosted compilation.
//!
//! Supported schema:
//!
//! ```toml
//! [app]
//! name = "onboarding"
//! version = "1.0.0"
//! root = "main"
//! host = "nuxie/workspace@1"
//! bundle_id = "com.acme.onboarding"
//! platform = "standalone" # or "nuxie"
//! targets = ["ios:apple_app_store", "android:google_play"]
//!
//! [dependencies]
//! "acme/kit" = { path = "./libs/kit", version = "^1.0.0" }
//!
//! [capabilities]
//! required = ["drafts.read"]
//!
//! [signing]
//! key_env = "NUX_SIGNING_KEY"
//! key_id = "acme-prod-2026"
//! ```
//!
//! Reusable Primer libraries use `[lib]` (mutually exclusive with `[app]`)
//! with required `name` and SemVer `version`, optional `host`, optional
//! `[dependencies]`, and optional `[exports]`.

use std::collections::{BTreeMap, BTreeSet};

use primer_compile::capabilities::is_valid_capability_id;
use primer_compile::library::{
    CatalogSpec, is_reserved_host_module_tag, is_reserved_package_name, is_valid_host_contract,
    is_valid_host_module_tag, is_valid_package_name,
};
use primer_plan::AdmissionBudget;

/// Canonical supported `<runtime>:<distribution>` target pairs in registry order
/// (mirroring `APP_PLATFORM_PAIR_REGISTRY` in `packages/models`).
pub const SUPPORTED_TARGET_PAIRS: &[(&str, &str)] = &[
    ("ios:apple_app_store", "iOS from the App Store"),
    ("ios:direct", "iOS distributed directly"),
    ("android:google_play", "Android from Google Play"),
    ("android:amazon_appstore", "Android from the Amazon Appstore"),
    ("android:direct", "Android distributed directly"),
    ("macos:apple_app_store", "macOS from the App Store"),
    ("macos:direct", "macOS distributed directly"),
    ("web:web", "Web"),
];

/// Supported top-level `nux.toml` table names.
pub const VALID_SECTIONS: &[&str] = &[
    "app",
    "lib",
    "capabilities",
    "dependencies",
    "exports",
    "host",
    "modules",
    "signing",
];

/// Supported built-in open-source `[app].catalog` preset identifiers.
pub const VALID_CATALOGS: &[&str] = &["hosted", "standalone", "sandboxed", "closed"];

/// Supported `[app].budget` identifiers.
pub const VALID_BUDGETS: &[&str] = &["mobile", "desktop", "workspace-tool"];

/// Reserved package prefixes owned by shipped libraries.
pub const RESERVED_PACKAGE_PREFIXES: &[&str] = &["nux", "nuxie"];

/// Maximum number of entries allowed under `[exports]` in a `[lib]` manifest.
pub const MAX_EXPORTS: usize = 256;

/// Maximum number of direct dependencies allowed under `[dependencies]`.
pub const MAX_DEPENDENCIES: usize = 128;

/// Whether a `nux.toml` manifest describes a runnable `[app]` or a reusable `[lib]`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProjectKind {
    #[default]
    App,
    Lib,
}

impl ProjectKind {
    /// Canonical `nux.toml` / JSON string identifier (`"app"` or `"lib"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Lib => "lib",
        }
    }
}

/// One dependency entry under `[dependencies]` in `nux.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DependencySpec {
    /// Optional relative local path to the dependency package directory.
    pub path: Option<String>,
    /// Optional SemVer requirement constraint (e.g. `"^1.0.0"`, `"~1.2.0"`, `"=1.0.0"`).
    pub version: Option<String>,
    /// Optional 64-lowercase-hex SHA-256 package content digest pin.
    pub sha256: Option<String>,
}

/// Parsed SemVer 2.0.0 version triple with optional prerelease identifier.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Option<String>,
}

impl SemVer {
    fn parse(raw: &str) -> Option<Self> {
        if raw.is_empty() || raw.len() > 128 {
            return None;
        }
        let (without_build, build) = match raw.split_once('+') {
            Some((head, b)) => (head, Some(b)),
            None => (raw, None),
        };
        if let Some(b) = build {
            if b.is_empty()
                || b.split('.').any(|seg| {
                    seg.is_empty()
                        || !seg
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                })
            {
                return None;
            }
        }
        let (core, pre) = match without_build.split_once('-') {
            Some((head, p)) => (head, Some(p)),
            None => (without_build, None),
        };
        if let Some(p) = pre {
            if p.is_empty()
                || p.split('.').any(|seg| {
                    if seg.is_empty()
                        || !seg
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                    {
                        return true;
                    }
                    seg.bytes().all(|c| c.is_ascii_digit())
                        && seg.len() > 1
                        && seg.starts_with('0')
                })
            {
                return None;
            }
        }
        let mut nums = core.split('.');
        let parse_num = |s: Option<&str>| -> Option<u64> {
            let s = s?;
            if s.is_empty()
                || (s.len() > 1 && s.starts_with('0'))
                || !s.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            s.parse::<u64>().ok()
        };
        let major = parse_num(nums.next())?;
        let minor = parse_num(nums.next())?;
        let patch = parse_num(nums.next())?;
        if nums.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
            prerelease: pre.map(str::to_owned),
        })
    }

    fn cmp_precedence(&self, other: &Self) -> std::cmp::Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.prerelease, &other.prerelease) {
                (None, None) => std::cmp::Ordering::Equal,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            })
    }
}

fn compare_prerelease(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ai = a.split('.');
    let mut bi = b.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(sa), Some(sb)) => {
                let na = sa.parse::<u64>().ok();
                let nb = sb.parse::<u64>().ok();
                let ord = match (na, nb) {
                    (Some(x), Some(y)) => x.cmp(&y),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => sa.cmp(sb),
                };
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SemVerComp {
    Any,
    Caret(SemVer),
    Tilde(SemVer),
    Exact(SemVer),
    Gt(SemVer),
    Ge(SemVer),
    Lt(SemVer),
    Le(SemVer),
}

impl SemVerComp {
    fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s == "*" {
            return Some(Self::Any);
        }
        if let Some(rest) = s.strip_prefix(">=") {
            return Some(Self::Ge(SemVer::parse(rest.trim())?));
        }
        if let Some(rest) = s.strip_prefix("<=") {
            return Some(Self::Le(SemVer::parse(rest.trim())?));
        }
        if let Some(rest) = s.strip_prefix('>') {
            return Some(Self::Gt(SemVer::parse(rest.trim())?));
        }
        if let Some(rest) = s.strip_prefix('<') {
            return Some(Self::Lt(SemVer::parse(rest.trim())?));
        }
        if let Some(rest) = s.strip_prefix('^') {
            return Some(Self::Caret(SemVer::parse(rest.trim())?));
        }
        if let Some(rest) = s.strip_prefix('~') {
            return Some(Self::Tilde(SemVer::parse(rest.trim())?));
        }
        if let Some(rest) = s.strip_prefix('=') {
            return Some(Self::Exact(SemVer::parse(rest.trim())?));
        }
        Some(Self::Exact(SemVer::parse(s)?))
    }

    fn req_version(&self) -> Option<&SemVer> {
        match self {
            Self::Any => None,
            Self::Caret(r)
            | Self::Tilde(r)
            | Self::Exact(r)
            | Self::Gt(r)
            | Self::Ge(r)
            | Self::Lt(r)
            | Self::Le(r) => Some(r),
        }
    }

    fn matches(&self, v: &SemVer) -> bool {
        match self {
            Self::Any => true,
            Self::Exact(req) => v.cmp_precedence(req) == std::cmp::Ordering::Equal,
            Self::Gt(req) => v.cmp_precedence(req) == std::cmp::Ordering::Greater,
            Self::Ge(req) => v.cmp_precedence(req) != std::cmp::Ordering::Less,
            Self::Lt(req) => v.cmp_precedence(req) == std::cmp::Ordering::Less,
            Self::Le(req) => v.cmp_precedence(req) != std::cmp::Ordering::Greater,
            Self::Tilde(req) => {
                v.cmp_precedence(req) != std::cmp::Ordering::Less
                    && v.major == req.major
                    && v.minor == req.minor
            }
            Self::Caret(req) => {
                if v.cmp_precedence(req) == std::cmp::Ordering::Less {
                    return false;
                }
                if req.major > 0 {
                    v.major == req.major
                } else if req.minor > 0 {
                    v.major == 0 && v.minor == req.minor
                } else {
                    v.major == 0 && v.minor == 0 && v.patch == req.patch
                }
            }
        }
    }
}

/// Returns `true` when `raw` is a valid strict SemVer 2.0.0 string
/// (for example `"1.0.0"`, `"2.1.0-rc.1"`).
pub fn is_valid_semver(raw: &str) -> bool {
    SemVer::parse(raw).is_some()
}

/// Returns `true` when `raw` is a valid SemVer requirement expression
/// (`^1.2.3`, `~1.2.3`, `=1.2.3`, `1.2.3`, `>=1.0.0, <2.0.0`, `*`).
pub fn is_valid_semver_req(raw: &str) -> bool {
    if raw.trim().is_empty() || raw.len() > 128 {
        return false;
    }
    raw.split(',').all(|part| SemVerComp::parse(part).is_some())
}

/// Evaluates whether strict SemVer `version` satisfies SemVer requirement `req`.
///
/// Prerelease versions (`1.2.3-rc.1`) only match when at least one comparator in
/// `req` explicitly specifies a prerelease on the same `(major, minor, patch)`
/// tuple, preventing unrequested prereleases from matching ranges like
/// `>=1.0.0, <2.0.0` or `*`.
pub fn semver_matches(version: &str, req: &str) -> bool {
    let Some(parsed) = SemVer::parse(version) else {
        return false;
    };
    if req.trim().is_empty() {
        return false;
    }
    let mut comps = Vec::new();
    for part in req.split(',') {
        let Some(comp) = SemVerComp::parse(part) else {
            return false;
        };
        comps.push(comp);
    }
    if parsed.prerelease.is_some() {
        let opted_in = comps.iter().any(|comp| {
            comp.req_version().is_some_and(|r| {
                r.prerelease.is_some()
                    && (r.major, r.minor, r.patch) == (parsed.major, parsed.minor, parsed.patch)
            })
        });
        if !opted_in {
            return false;
        }
    }
    comps.iter().all(|comp| comp.matches(&parsed))
}

fn is_lowercase_sha256_hex(raw: &str) -> bool {
    raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_valid_export_subpath(subpath: &str) -> bool {
    if subpath == "." {
        return true;
    }
    if subpath.is_empty()
        || subpath.len() > 128
        || subpath.starts_with('/')
        || subpath.ends_with('/')
        || subpath.ends_with(crate::SOURCE)
        || subpath.contains('\\')
        || subpath.contains('\0')
    {
        return false;
    }
    subpath.split('/').all(|seg| {
        !seg.is_empty()
            && seg != "."
            && seg != ".."
            && seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    })
}

fn normalize_export_target(subpath: &str, raw: &str, line_no: usize) -> Result<String, String> {
    if raw.is_empty() || raw.contains('\0') || raw.contains('\\') || raw.starts_with('/') {
        return Err(format!(
            "`nux.toml` line {line_no}: export `{subpath}` target `{raw}` must be a relative `.pr` file inside the library"
        ));
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in raw.split('/') {
        match seg {
            "" | "." => continue,
            ".." => {
                return Err(format!(
                    "`nux.toml` line {line_no}: export `{subpath}` target `{raw}` must not contain `..`"
                ));
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if joined.is_empty() || !joined.ends_with(crate::SOURCE) {
        return Err(format!(
            "`nux.toml` line {line_no}: export `{subpath}` target `{raw}` must be a relative `{}` file",
            crate::SOURCE
        ));
    }
    Ok(joined)
}

/// Returns `true` when `pair` is a supported canonical `<runtime>:<distribution>` target.
pub fn is_supported_target_pair(pair: &str) -> bool {
    SUPPORTED_TARGET_PAIRS.iter().any(|(key, _)| *key == pair)
}

/// Validates target pairs against [`SUPPORTED_TARGET_PAIRS`], rejecting unknown
/// pairs and duplicates, and returns them ordered in canonical registry order.
pub fn validate_and_order_targets(pairs: &[String]) -> Result<Vec<&'static str>, String> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for pair in pairs {
        let Some((_, label)) = SUPPORTED_TARGET_PAIRS
            .iter()
            .find(|(key, _)| *key == pair.as_str())
        else {
            return Err(format!(
                "'{pair}' is not a supported platform; use a runtime and store, such as ios:apple_app_store for iOS from the App Store"
            ));
        };
        if !seen.insert(pair.as_str()) {
            return Err(format!("{label} is targeted twice; keep it once"));
        }
    }
    Ok(SUPPORTED_TARGET_PAIRS
        .iter()
        .filter(|(pair, _)| seen.contains(*pair))
        .map(|(pair, _)| *pair)
        .collect())
}

/// Why a surgical edit to `[app].targets` in `nux.toml` lands nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetsEditError {
    /// The file's current `targets` no longer match what the caller read.
    Changed,
    /// One or more requested target pairs are unknown or duplicated.
    Invalid(String),
    /// Existing `nux.toml` could not be parsed or safely rewritten.
    Unwritable(String),
}

/// Returns the relative `.pr` entry source path for an Experience folder based
/// on its optional `nux.toml` configuration (defaults to `"main.pr"`).
pub fn folder_root_source(config: Option<&ProjectConfig>) -> String {
    let root = config
        .and_then(|cfg| cfg.root.as_deref())
        .unwrap_or(crate::ROOT);
    format!("{root}{}", crate::SOURCE)
}

/// Name of the optional manifest file at the root of an Experience folder.
pub const MANIFEST_FILE_NAME: &str = "nux.toml";

/// Maximum accepted size of `nux.toml` (`64 KiB`).
pub const MAX_CONFIG_BYTES: usize = 64 * 1024;

/// Maximum safe JSON integer accepted for `[app].version` or `bundle_version` (`2^53 - 1`).
pub const MAX_BUNDLE_VERSION: u64 = 9_007_199_254_740_991;

/// Target platform configured by `[app].platform` or CLI flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetPlatform {
    Standalone,
    Nuxie,
}

impl TargetPlatform {
    /// Canonical `nux.toml` string identifier for this target platform.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standalone => "standalone",
            Self::Nuxie => "nuxie",
        }
    }
}

/// Typed host module entrypoint declaration under `[modules]` (admitted only
/// when the resolved catalog permits trusted host escape hatches).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostModuleConfig {
    pub web: Option<String>,
    pub apple: Option<String>,
}

/// Parsed `nux.toml` configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectConfig {
    pub kind: ProjectKind,
    pub name: Option<String>,
    pub package_version: Option<String>,
    pub host: Option<String>,
    pub root: Option<String>,
    pub bundle_id: Option<String>,
    pub platform: Option<TargetPlatform>,
    pub catalog: Option<CatalogSpec<'static>>,
    pub budget: AdmissionBudget,
    pub host_hatches: bool,
    pub targets: Option<Vec<String>>,
    pub version: Option<u64>,
    pub required_capabilities: Option<Vec<String>>,
    pub dependencies: BTreeMap<String, DependencySpec>,
    /// Explicit `[exports]` map on `[lib]` manifests: `None` when `[exports]` is
    /// omitted (implicit export of all `.pr` files); `Some(map)` when `[exports]`
    /// was explicitly declared (an empty map exports zero public modules).
    pub exports: Option<BTreeMap<String, String>>,
    pub modules: BTreeMap<String, HostModuleConfig>,
    pub signing_key_env: Option<String>,
    pub signing_key_id: Option<String>,
}

impl ProjectConfig {
    /// Returns the effective [`CatalogSpec`] configured by `nux.toml`,
    /// defaulting to [`CatalogSpec::STANDALONE`] when `platform = "standalone"`
    /// and [`CatalogSpec::HOSTED`] otherwise.
    pub fn effective_catalog(&self) -> CatalogSpec<'static> {
        self.catalog.unwrap_or(match self.platform {
            Some(TargetPlatform::Standalone) => CatalogSpec::STANDALONE,
            Some(TargetPlatform::Nuxie) | None => CatalogSpec::HOSTED,
        })
    }

    /// Resolves the effective [`CatalogSpec`] when a CLI `--platform` flag
    /// may also be supplied, refusing incompatible combinations.
    pub fn resolve_catalog(
        &self,
        cli_platform: Option<TargetPlatform>,
    ) -> Result<CatalogSpec<'static>, String> {
        match cli_platform {
            Some(TargetPlatform::Nuxie) => {
                if let Some(catalog) = self.catalog.filter(|c| c.is_standalone()) {
                    return Err(format!(
                        "`--platform nuxie` cannot be combined with `[app].catalog = \"{}\"` in `nux.toml`",
                        catalog.as_str()
                    ));
                }
                if self.budget != AdmissionBudget::Mobile {
                    return Err(format!(
                        "`--platform nuxie` cannot be combined with `[app].budget = \"{}\"` in `nux.toml`",
                        self.budget.as_str()
                    ));
                }
                if self.host_hatches || !self.modules.is_empty() {
                    return Err(
                        "`--platform nuxie` cannot be combined with `[host]` or `[modules]` in `nux.toml`"
                            .to_owned(),
                    );
                }
                Ok(CatalogSpec::HOSTED)
            }
            Some(TargetPlatform::Standalone) => {
                if self.catalog.is_some_and(|c| !c.is_standalone()) {
                    return Err(
                        "`--platform standalone` cannot be combined with `[app].catalog = \"hosted\"` in `nux.toml`"
                            .to_owned(),
                    );
                }
                Ok(self.catalog.unwrap_or(CatalogSpec::STANDALONE))
            }
            None => Ok(self.effective_catalog()),
        }
    }

    /// Returns whether this project configuration is compatible with hosted
    /// Nuxie Cloud delivery (`--format delivery` / `nuxie.nux-publication.v1`).
    pub fn check_delivery_compatible(&self) -> Result<(), String> {
        if self.kind == ProjectKind::Lib {
            return Err(
                "`--format delivery` cannot be used with a `[lib]` package manifest".to_owned(),
            );
        }
        if let Some(catalog) = self.catalog.filter(|c| c.is_standalone()) {
            return Err(format!(
                "`--format delivery` cannot be used with `[app].catalog = \"{}\"` in `nux.toml` (use `--format bundle`)",
                catalog.as_str()
            ));
        }
        if self.budget != AdmissionBudget::Mobile {
            return Err(format!(
                "`--format delivery` requires `[app].budget = \"mobile\"`, not `{}`",
                self.budget.as_str()
            ));
        }
        if self.host_hatches || !self.modules.is_empty() {
            return Err(
                "`--format delivery` cannot be used with `[host]` or `[modules]` in `nux.toml` (use `--format bundle`)"
                    .to_owned(),
            );
        }
        Ok(())
    }

    /// Serializes this parsed [`ProjectConfig`] into the canonical camelCase
    /// JSON schema shared across Rust, WASM, and JS/TS callers.
    pub fn to_json(&self) -> String {
        use primer_compile::json_string;
        use std::fmt::Write as _;

        let opt_str = |value: Option<&str>| match value {
            Some(s) => json_string(s),
            None => "null".to_owned(),
        };

        let mut out = String::from("{");
        let _ = write!(out, "\"kind\":{},", json_string(self.kind.as_str()));
        let _ = write!(out, "\"name\":{},", opt_str(self.name.as_deref()));
        let _ = write!(
            out,
            "\"packageVersion\":{},",
            opt_str(self.package_version.as_deref())
        );
        let _ = write!(out, "\"host\":{},", opt_str(self.host.as_deref()));
        let _ = write!(out, "\"root\":{},", opt_str(self.root.as_deref()));
        let _ = write!(out, "\"bundleId\":{},", opt_str(self.bundle_id.as_deref()));
        let _ = write!(
            out,
            "\"platform\":{},",
            opt_str(self.platform.map(TargetPlatform::as_str))
        );
        let _ = write!(
            out,
            "\"catalog\":{},",
            opt_str(self.catalog.as_ref().map(CatalogSpec::as_str))
        );
        let _ = write!(
            out,
            "\"effectiveCatalog\":{},",
            json_string(self.effective_catalog().as_str())
        );
        let _ = write!(out, "\"budget\":{},", json_string(self.budget.as_str()));
        let _ = write!(out, "\"hostHatches\":{},", self.host_hatches);
        match &self.targets {
            None => out.push_str("\"targets\":null,"),
            Some(targets) => {
                out.push_str("\"targets\":[");
                for (idx, pair) in targets.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    out.push_str(&json_string(pair));
                }
                out.push_str("],");
            }
        }
        match self.version {
            None => out.push_str("\"version\":null,"),
            Some(version) => {
                let _ = write!(out, "\"version\":{version},");
            }
        }
        match &self.required_capabilities {
            None => out.push_str("\"requiredCapabilities\":null,"),
            Some(caps) => {
                out.push_str("\"requiredCapabilities\":[");
                for (idx, cap) in caps.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    out.push_str(&json_string(cap));
                }
                out.push_str("],");
            }
        }
        out.push_str("\"dependencies\":{");
        for (idx, (pkg, spec)) in self.dependencies.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{}:{{\"path\":{},\"version\":{},\"sha256\":{}}}",
                json_string(pkg),
                opt_str(spec.path.as_deref()),
                opt_str(spec.version.as_deref()),
                opt_str(spec.sha256.as_deref()),
            );
        }
        out.push_str("},\"exports\":");
        match &self.exports {
            None => out.push_str("null"),
            Some(exports) => {
                out.push('{');
                for (idx, (subpath, target)) in exports.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    let _ = write!(out, "{}:{}", json_string(subpath), json_string(target));
                }
                out.push('}');
            }
        }
        out.push_str(",\"modules\":{");
        for (idx, (tag, module)) in self.modules.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{}:{{\"web\":{},\"apple\":{}}}",
                json_string(tag),
                opt_str(module.web.as_deref()),
                opt_str(module.apple.as_deref()),
            );
        }
        out.push_str("},");
        let _ = write!(
            out,
            "\"signingKeyEnv\":{},",
            opt_str(self.signing_key_env.as_deref())
        );
        let _ = write!(
            out,
            "\"signingKeyId\":{}",
            opt_str(self.signing_key_id.as_deref())
        );
        out.push('}');
        out
    }
}

/// Validates raw `nux.toml` bytes (checking [`MAX_CONFIG_BYTES`] and strict
/// UTF-8) before delegating to [`parse_project_config`].
pub fn parse_project_config_bytes(bytes: &[u8]) -> Result<ProjectConfig, String> {
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(format!("`nux.toml` exceeds {MAX_CONFIG_BYTES} bytes"));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "`nux.toml` is not valid UTF-8 text".to_owned())?;
    parse_project_config(text)
}

/// Parses `nux.toml` text (enforcing [`MAX_CONFIG_BYTES`] via
/// [`parse_project_config_bytes`]) and returns the canonical JSON envelope
/// `{"ok":true,"config":{...}}` or `{"ok":false,"error":"..."}` for WASM and
/// cross-language callers.
pub fn parse_project_config_json(text: &str) -> String {
    use primer_compile::json_string;

    match parse_project_config_bytes(text.as_bytes()) {
        Ok(cfg) => format!("{{\"ok\":true,\"config\":{}}}", cfg.to_json()),
        Err(error) => format!("{{\"ok\":false,\"error\":{}}}", json_string(&error)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Section {
    App,
    Lib,
    Capabilities,
    Dependencies,
    Exports,
    Host,
    Modules,
    Signing,
}

fn parse_section_name(name: &str, line_no: usize) -> Result<Section, String> {
    match name {
        "app" => Ok(Section::App),
        "lib" => Ok(Section::Lib),
        "capabilities" => Ok(Section::Capabilities),
        "dependencies" => Ok(Section::Dependencies),
        "exports" => Ok(Section::Exports),
        "host" => Ok(Section::Host),
        "modules" => Ok(Section::Modules),
        "signing" => Ok(Section::Signing),
        other => Err(format!(
            "`nux.toml` line {line_no}: unknown section `[{other}]` (expected `[app]`, `[lib]`, `[capabilities]`, `[dependencies]`, `[exports]`, `[host]`, `[modules]`, or `[signing]`)"
        )),
    }
}

/// Validates a `keyId` against the canonical grammar `^[A-Za-z0-9_.-]{1,64}$`.
fn is_valid_key_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// Parses `nux.toml` supporting standard TOML 1.0 syntax for the `[app]` /
/// `[lib]` project schema while rejecting BOMs, duplicate sections/keys,
/// mutually exclusive `[app]` + `[lib]`, unknown sections/keys, reserved
/// `nux`/`nuxie` package names, and raw key material in `signing.key_env`.
pub fn parse_project_config(text: &str) -> Result<ProjectConfig, String> {
    if text.starts_with('\u{feff}') {
        return Err("`nux.toml` must not start with a UTF-8 BOM".to_owned());
    }
    let mut cfg = ProjectConfig::default();
    let mut current: Option<Section> = None;
    let mut seen_sections: BTreeSet<Section> = BTreeSet::new();
    let mut implicit_sections: BTreeSet<Section> = BTreeSet::new();
    let mut seen_keys: BTreeSet<(Section, String)> = BTreeSet::new();
    let mut saw_app_section = false;
    let mut saw_lib_section = false;
    let mut saw_capabilities_section = false;
    let mut saw_exports_section = false;
    let mut saw_host_section = false;
    let mut saw_modules_section = false;
    let mut saw_signing_section = false;
    let mut saw_int_version = false;
    let mut saw_bundle_version = false;

    let mut lines = text.lines().enumerate().peekable();
    while let Some((idx, raw_line)) = lines.next() {
        let line_no = idx.saturating_add(1);
        let line = strip_comment(raw_line, line_no)?.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[') {
            if inner.starts_with('[') {
                return Err(format!(
                    "`nux.toml` line {line_no}: array-of-tables headers are not supported"
                ));
            }
            let Some(raw_header) = inner.strip_suffix(']') else {
                return Err(format!("`nux.toml` line {line_no}: unterminated section header"));
            };
            let parts = parse_dotted_key(raw_header.trim(), line_no)?;
            if parts.len() != 1 {
                return Err(format!(
                    "`nux.toml` line {line_no}: nested tables are not supported in `nux.toml`"
                ));
            }
            let Some(section_name) = parts.first() else {
                return Err(format!("`nux.toml` line {line_no}: empty section header"));
            };
            let section = parse_section_name(section_name, line_no)?;
            match section {
                Section::App => saw_app_section = true,
                Section::Lib => saw_lib_section = true,
                Section::Capabilities => saw_capabilities_section = true,
                Section::Exports => saw_exports_section = true,
                Section::Host => saw_host_section = true,
                Section::Modules => saw_modules_section = true,
                Section::Signing => saw_signing_section = true,
                Section::Dependencies => {}
            }
            if implicit_sections.contains(&section) || !seen_sections.insert(section) {
                return Err(format!(
                    "`nux.toml` line {line_no}: duplicate section `[{section_name}]`"
                ));
            }
            current = Some(section);
            continue;
        }

        let (key_parts, raw_val_head) = split_key_value(line, line_no)?;
        let owned_val: String;
        let raw_val: &str = if raw_val_head.starts_with('[') || raw_val_head.starts_with('{') {
            let mut balance = delimiter_balance(raw_val_head, line_no)?;
            if balance == 0 {
                raw_val_head
            } else {
                let mut acc = raw_val_head.to_owned();
                while balance > 0 {
                    let Some((next_idx, next_raw)) = lines.next() else {
                        return Err(format!(
                            "`nux.toml` line {line_no}: unterminated array or inline table"
                        ));
                    };
                    let next_line_no = next_idx.saturating_add(1);
                    let next_trimmed = strip_comment(next_raw, next_line_no)?.trim();
                    if next_trimmed.is_empty() {
                        continue;
                    }
                    acc.push(' ');
                    acc.push_str(next_trimmed);
                    balance = delimiter_balance(&acc, next_line_no)?;
                }
                owned_val = acc;
                owned_val.as_str()
            }
        } else {
            raw_val_head
        };
        if current.is_none()
            && key_parts.len() == 1
            && raw_val.starts_with('{')
            && raw_val.ends_with('}')
        {
            let Some(section_name) = key_parts.first() else {
                return Err(format!("`nux.toml` line {line_no}: empty inline table key"));
            };
            let section = parse_section_name(section_name, line_no)?;
            match section {
                Section::App => saw_app_section = true,
                Section::Lib => saw_lib_section = true,
                Section::Capabilities => saw_capabilities_section = true,
                Section::Exports => saw_exports_section = true,
                Section::Host => saw_host_section = true,
                Section::Modules => saw_modules_section = true,
                Section::Signing => saw_signing_section = true,
                Section::Dependencies => {}
            }
            if implicit_sections.contains(&section) || !seen_sections.insert(section) {
                return Err(format!(
                    "`nux.toml` line {line_no}: duplicate section `{section_name}`"
                ));
            }
            let inner = raw_val
                .get(1..raw_val.len().saturating_sub(1))
                .unwrap_or("")
                .trim();
            if !inner.is_empty() {
                for entry in split_inline_table_entries(inner, line_no)? {
                    let (sub_parts, sub_val) = split_key_value(entry, line_no)?;
                    let [sub_key] = sub_parts.as_slice() else {
                        return Err(format!(
                            "`nux.toml` line {line_no}: nested keys are not supported in inline table `{section_name}`"
                        ));
                    };
                    if !seen_keys.insert((section, sub_key.clone())) {
                        return Err(format!(
                            "`nux.toml` line {line_no}: duplicate key `{sub_key}`"
                        ));
                    }
                    apply_section_entry(
                        &mut cfg,
                        section,
                        sub_key,
                        sub_val,
                        line_no,
                        &mut saw_int_version,
                        &mut saw_bundle_version,
                    )?;
                }
            }
            continue;
        }
        let (section, key) = match (current, key_parts.as_slice()) {
            (Some(sec), [k]) => (sec, k.clone()),
            (None, [sec_name, k]) => {
                let sec = parse_section_name(sec_name, line_no)?;
                if seen_sections.contains(&sec) {
                    return Err(format!(
                        "`nux.toml` line {line_no}: duplicate section `{sec_name}`"
                    ));
                }
                match sec {
                    Section::App => saw_app_section = true,
                    Section::Lib => saw_lib_section = true,
                    Section::Capabilities => saw_capabilities_section = true,
                    Section::Exports => saw_exports_section = true,
                    Section::Host => saw_host_section = true,
                    Section::Modules => saw_modules_section = true,
                    Section::Signing => saw_signing_section = true,
                    Section::Dependencies => {}
                }
                implicit_sections.insert(sec);
                (sec, k.clone())
            }
            (None, [_]) => {
                return Err(format!(
                    "`nux.toml` line {line_no}: key-value entry must appear under `[app]`, `[lib]`, `[capabilities]`, `[dependencies]`, `[exports]`, `[host]`, `[modules]`, or `[signing]`"
                ));
            }
            _ => {
                return Err(format!(
                    "`nux.toml` line {line_no}: unsupported nested key path"
                ));
            }
        };
        if !seen_keys.insert((section, key.clone())) {
            return Err(format!(
                "`nux.toml` line {line_no}: duplicate key `{key}`"
            ));
        }

        apply_section_entry(
            &mut cfg,
            section,
            &key,
            raw_val,
            line_no,
            &mut saw_int_version,
            &mut saw_bundle_version,
        )?;
    }

    if saw_app_section && saw_lib_section {
        return Err(
            "`nux.toml` cannot declare both `[app]` and `[lib]` (a package is either an app or a library)"
                .to_owned(),
        );
    }
    if saw_lib_section {
        cfg.kind = ProjectKind::Lib;
        if cfg.name.is_none() {
            return Err("`nux.toml`: `[lib]` requires a `name` field".to_owned());
        }
        if cfg.package_version.is_none() {
            return Err("`nux.toml`: `[lib]` requires a SemVer `version` field".to_owned());
        }
        if saw_capabilities_section {
            return Err("`nux.toml`: `[capabilities]` is only allowed in `[app]` manifests, not `[lib]`".to_owned());
        }
        if saw_host_section {
            return Err("`nux.toml`: `[host]` is only allowed in `[app]` manifests, not `[lib]`".to_owned());
        }
        if saw_modules_section {
            return Err("`nux.toml`: `[modules]` is only allowed in `[app]` manifests, not `[lib]`".to_owned());
        }
        if saw_signing_section {
            return Err("`nux.toml`: `[signing]` is only allowed in `[app]` manifests, not `[lib]`".to_owned());
        }
        if saw_exports_section && cfg.exports.is_none() {
            cfg.exports = Some(BTreeMap::new());
        }
        return Ok(cfg);
    }

    if saw_exports_section {
        return Err("`nux.toml`: `[exports]` is only allowed in `[lib]` manifests".to_owned());
    }
    if saw_int_version && saw_bundle_version {
        return Err(
            "`nux.toml`: `[app]` cannot set both integer `version` and `bundle_version`".to_owned(),
        );
    }
    if cfg.platform == Some(TargetPlatform::Nuxie)
        && cfg.catalog.is_some_and(|c| c.is_standalone())
    {
        return Err(format!(
            "`nux.toml`: `[app].catalog = \"{}\"` cannot be combined with `platform = \"nuxie\"`",
            cfg.effective_catalog().as_str()
        ));
    }
    if cfg.platform == Some(TargetPlatform::Standalone)
        && cfg.catalog.is_some_and(|c| !c.is_standalone())
    {
        return Err(
            "`nux.toml`: `[app].catalog = \"hosted\"` cannot be combined with `platform = \"standalone\"`"
                .to_owned(),
        );
    }
    let effective_catalog = cfg.effective_catalog();
    if cfg.budget != AdmissionBudget::Mobile && !effective_catalog.is_standalone() {
        return Err(format!(
            "`nux.toml`: `[app].budget = \"{}\"` cannot be used with `hosted` catalog (use `mobile` or a standalone catalog)",
            cfg.budget.as_str()
        ));
    }
    if (saw_host_section || cfg.host_hatches) && !effective_catalog.allows_host_features() {
        return Err(format!(
            "`nux.toml`: `[host]` is not allowed under catalog `{}` (requires `standalone`)",
            effective_catalog.as_str()
        ));
    }
    if (saw_modules_section || !cfg.modules.is_empty()) && !effective_catalog.allows_host_features()
    {
        return Err(format!(
            "`nux.toml`: `[modules]` is not allowed under catalog `{}` (requires `standalone`)",
            effective_catalog.as_str()
        ));
    }

    Ok(cfg)
}

/// Normalizes a `[dependencies]` directory path for hosted repository snapshots,
/// enforcing strict containment inside a subdirectory of the snapshot root.
///
/// Rejects empty paths, leading `/` or `\`, Windows drive prefixes, `..`
/// traversals, NUL bytes, backslashes, and paths resolving to the snapshot
/// root itself (such as `"."`). Returns a slash-joined relative directory path
/// without leading `./` or trailing `/` (e.g. `"./libs/acme/"` -> `"libs/acme"`).
pub fn normalize_snapshot_dependency_dir(package: &str, raw: &str) -> Result<String, String> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(format!("dependency `{package}` path must not be empty or contain NUL bytes"));
    }
    if raw.starts_with('/') || raw.contains('\\') {
        return Err(format!(
            "dependency `{package}` path `{raw}` must be a relative path inside the repository snapshot (no leading `/` or backslashes)"
        ));
    }
    if raw.as_bytes().get(1) == Some(&b':') {
        return Err(format!(
            "dependency `{package}` path `{raw}` must be a relative path inside the repository snapshot"
        ));
    }
    let mut parts: Vec<&str> = Vec::new();
    for segment in raw.split('/') {
        match segment {
            "" | "." => continue,
            ".." => {
                return Err(format!(
                    "dependency `{package}` path `{raw}` must stay within the repository snapshot (`..` is not allowed)"
                ));
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return Err(format!(
            "dependency `{package}` path `{raw}` must point to a subdirectory inside the repository snapshot, not the project root"
        ));
    }
    Ok(parts.join("/"))
}

fn apply_section_entry(
    cfg: &mut ProjectConfig,
    section: Section,
    key: &str,
    raw_val: &str,
    line_no: usize,
    saw_int_version: &mut bool,
    saw_bundle_version: &mut bool,
) -> Result<(), String> {
    match section {
        Section::App => match key {
            "name" => {
                let val = parse_toml_string(raw_val, line_no)?;
                if !is_valid_package_name(&val) {
                    return Err(format!(
                        "`nux.toml` line {line_no}: invalid `app.name` `{val}`"
                    ));
                }
                cfg.name = Some(val);
            }
            "host" => {
                let val = parse_toml_string(raw_val, line_no)?;
                if !is_valid_host_contract(&val) {
                    return Err(format!(
                        "`nux.toml` line {line_no}: invalid `app.host` `{val}` (expected `<namespace>/<contract>@<major>`, e.g. `nuxie/workspace@1`)"
                    ));
                }
                cfg.host = Some(val);
            }
            "root" => {
                let val = parse_toml_string(raw_val, line_no)?;
                if val.trim().is_empty() {
                    return Err(format!(
                        "`nux.toml` line {line_no}: `app.root` must not be empty"
                    ));
                }
                cfg.root = Some(val);
            }
            "bundle_id" => {
                let val = parse_toml_string(raw_val, line_no)?;
                if val.trim().is_empty() {
                    return Err(format!(
                        "`nux.toml` line {line_no}: `app.bundle_id` must not be empty"
                    ));
                }
                cfg.bundle_id = Some(val);
            }
            "platform" => {
                let val = parse_toml_string(raw_val, line_no)?;
                cfg.platform = Some(match val.as_str() {
                    "standalone" => TargetPlatform::Standalone,
                    "nuxie" => TargetPlatform::Nuxie,
                    other => {
                        return Err(format!(
                            "`nux.toml` line {line_no}: `app.platform` must be `standalone` or `nuxie`, not `{other}`"
                        ));
                    }
                });
            }
            "catalog" => {
                let val = parse_toml_string(raw_val, line_no)?;
                let Some(catalog) = CatalogSpec::from_preset(&val) else {
                    return Err(format!(
                        "`nux.toml` line {line_no}: `app.catalog` must be `hosted`, `standalone`, `sandboxed`, or `closed`, not `{val}`"
                    ));
                };
                cfg.catalog = Some(catalog);
            }
            "budget" => {
                let val = parse_toml_string(raw_val, line_no)?;
                let Some(budget) = AdmissionBudget::parse(&val) else {
                    return Err(format!(
                        "`nux.toml` line {line_no}: `app.budget` must be `mobile`, `desktop`, or `workspace-tool`, not `{val}`"
                    ));
                };
                cfg.budget = budget;
            }
            "targets" => {
                let targets = parse_toml_string_array(raw_val, line_no)?;
                validate_and_order_targets(&targets).map_err(|msg| {
                    format!("`nux.toml` line {line_no}: invalid `app.targets`: {msg}")
                })?;
                cfg.targets = Some(targets);
            }
            "version" => {
                if raw_val.starts_with('"') || raw_val.starts_with('\'') {
                    let val = parse_toml_string(raw_val, line_no)?;
                    if !is_valid_semver(&val) {
                        return Err(format!(
                            "`nux.toml` line {line_no}: `app.version` string `{val}` must be valid SemVer (e.g. `1.0.0`)"
                        ));
                    }
                    cfg.package_version = Some(val);
                } else {
                    let v = parse_toml_positive_int(raw_val, line_no)?;
                    cfg.version = Some(v);
                    *saw_int_version = true;
                }
            }
            "bundle_version" => {
                let v = parse_toml_positive_int(raw_val, line_no)?;
                cfg.version = Some(v);
                *saw_bundle_version = true;
            }
            other => {
                return Err(format!(
                    "`nux.toml` line {line_no}: unknown key `{other}` in `[app]`"
                ));
            }
        },
        Section::Lib => match key {
            "name" => {
                let val = parse_toml_string(raw_val, line_no)?;
                if is_reserved_package_name(&val) {
                    return Err(format!(
                        "`nux.toml` line {line_no}: library name `{val}` is in a reserved namespace"
                    ));
                }
                if !is_valid_package_name(&val) {
                    return Err(format!(
                        "`nux.toml` line {line_no}: invalid `lib.name` `{val}`"
                    ));
                }
                cfg.name = Some(val);
            }
            "version" => {
                let val = parse_toml_string(raw_val, line_no)?;
                if !is_valid_semver(&val) {
                    return Err(format!(
                        "`nux.toml` line {line_no}: `lib.version` `{val}` must be valid SemVer (e.g. `1.0.0`)"
                    ));
                }
                cfg.package_version = Some(val);
            }
            "host" => {
                let val = parse_toml_string(raw_val, line_no)?;
                if !is_valid_host_contract(&val) {
                    return Err(format!(
                        "`nux.toml` line {line_no}: invalid `lib.host` `{val}` (expected `<namespace>/<contract>@<major>`, e.g. `nuxie/workspace@1`)"
                    ));
                }
                cfg.host = Some(val);
            }
            "root" => {
                let val = parse_toml_string(raw_val, line_no)?;
                if val.trim().is_empty() {
                    return Err(format!(
                        "`nux.toml` line {line_no}: `lib.root` must not be empty"
                    ));
                }
                cfg.root = Some(val);
            }
            other => {
                return Err(format!(
                    "`nux.toml` line {line_no}: unknown key `{other}` in `[lib]`"
                ));
            }
        },
        Section::Capabilities => match key {
            "required" => {
                let caps = parse_toml_string_array(raw_val, line_no)?;
                if caps.len() > primer_compile::capabilities::MAX_REQUIRED_CAPABILITIES {
                    return Err(format!(
                        "`nux.toml` line {line_no}: `capabilities.required` lists {} capabilities, exceeding the maximum of {}",
                        caps.len(),
                        primer_compile::capabilities::MAX_REQUIRED_CAPABILITIES
                    ));
                }
                let mut seen: BTreeSet<String> = BTreeSet::new();
                for cap in &caps {
                    if !is_valid_capability_id(cap) {
                        return Err(format!(
                            "`nux.toml` line {line_no}: invalid capability identifier `{cap}` in `capabilities.required`"
                        ));
                    }
                    if !seen.insert(cap.clone()) {
                        return Err(format!(
                            "`nux.toml` line {line_no}: duplicate capability `{cap}` in `capabilities.required`"
                        ));
                    }
                }
                cfg.required_capabilities = Some(caps);
            }
            other => {
                return Err(format!(
                    "`nux.toml` line {line_no}: unknown key `{other}` in `[capabilities]`"
                ));
            }
        },
        Section::Dependencies => {
            if cfg.dependencies.len() >= MAX_DEPENDENCIES {
                return Err(format!(
                    "`nux.toml` line {line_no}: `[dependencies]` exceeds the maximum of {MAX_DEPENDENCIES} entries"
                ));
            }
            if is_reserved_package_name(key) {
                return Err(format!(
                    "`nux.toml` line {line_no}: dependency `{key}` is in a reserved namespace"
                ));
            }
            if !is_valid_package_name(key) {
                return Err(format!(
                    "`nux.toml` line {line_no}: invalid dependency package name `{key}`"
                ));
            }
            let spec = parse_dependency_spec(key, raw_val, line_no)?;
            cfg.dependencies.insert(key.to_owned(), spec);
        }
        Section::Exports => {
            let exports = cfg.exports.get_or_insert_with(BTreeMap::new);
            if exports.len() >= MAX_EXPORTS {
                return Err(format!(
                    "`nux.toml` line {line_no}: `[exports]` exceeds the maximum of {MAX_EXPORTS} entries"
                ));
            }
            if !is_valid_export_subpath(key) {
                return Err(format!(
                    "`nux.toml` line {line_no}: invalid export subpath `{key}` (use `.` or a relative subpath without `.pr`)"
                ));
            }
            let raw_target = parse_toml_string(raw_val, line_no)?;
            let target = normalize_export_target(key, &raw_target, line_no)?;
            exports.insert(key.to_owned(), target);
        }
        Section::Host => match key {
            "hatches" => {
                cfg.host_hatches = match raw_val {
                    "true" => true,
                    "false" => false,
                    other => {
                        return Err(format!(
                            "`nux.toml` line {line_no}: `host.hatches` must be a boolean (`true` or `false`), not `{other}`"
                        ));
                    }
                };
            }
            other => {
                return Err(format!(
                    "`nux.toml` line {line_no}: unknown key `{other}` in `[host]`"
                ));
            }
        },
        Section::Modules => {
            if is_reserved_host_module_tag(key) {
                return Err(format!(
                    "`nux.toml` line {line_no}: module tag `{key}` is reserved by a shipped library"
                ));
            }
            if !is_valid_host_module_tag(key) {
                return Err(format!(
                    "`nux.toml` line {line_no}: invalid module tag `{key}` (expected lowercase hyphenated custom tag like `nuxie-canvas`)"
                ));
            }
            let module = parse_host_module_config(key, raw_val, line_no)?;
            cfg.modules.insert(key.to_owned(), module);
        }
        Section::Signing => match key {
            "key_env" => {
                let val = parse_toml_string(raw_val, line_no)?;
                if !is_valid_env_var_name(&val) {
                    return Err(format!(
                        "`nux.toml` line {line_no}: `signing.key_env` must be a valid environment variable name (never store raw private keys in `nux.toml`)"
                    ));
                }
                cfg.signing_key_env = Some(val);
            }
            "key_id" => {
                let val = parse_toml_string(raw_val, line_no)?;
                if !is_valid_key_id(&val) {
                    return Err(format!(
                        "`nux.toml` line {line_no}: `signing.key_id` must match [A-Za-z0-9_.-]{{1,64}}"
                    ));
                }
                cfg.signing_key_id = Some(val);
            }
            other => {
                return Err(format!(
                    "`nux.toml` line {line_no}: unknown key `{other}` in `[signing]`"
                ));
            }
        },
    }
    Ok(())
}

/// Parses a `[dependencies]` entry: a relative path string (`"../shared"`), a
/// SemVer requirement string (`"^1.0.0"`), or an inline table
/// `{ path = "...", version = "...", sha256 = "..." }`.
fn parse_dependency_spec(
    pkg: &str,
    raw_val: &str,
    line_no: usize,
) -> Result<DependencySpec, String> {
    if raw_val.starts_with('{') && raw_val.ends_with('}') {
        let inner = raw_val
            .get(1..raw_val.len().saturating_sub(1))
            .unwrap_or("")
            .trim();
        if inner.is_empty() {
            return Err(format!(
                "`nux.toml` line {line_no}: dependency `{pkg}` must specify at least `path` or `version`"
            ));
        }
        let mut spec = DependencySpec::default();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for entry in split_inline_table_entries(inner, line_no)? {
            let (parts, val) = split_key_value(entry, line_no)?;
            let [field] = parts.as_slice() else {
                return Err(format!(
                    "`nux.toml` line {line_no}: nested keys are not supported in dependency `{pkg}`"
                ));
            };
            if !seen.insert(field.clone()) {
                return Err(format!(
                    "`nux.toml` line {line_no}: duplicate key `{field}` in dependency `{pkg}`"
                ));
            }
            let s = parse_toml_string(val, line_no)?;
            match field.as_str() {
                "path" => {
                    if s.trim().is_empty() {
                        return Err(format!(
                            "`nux.toml` line {line_no}: dependency `{pkg}.path` must not be empty"
                        ));
                    }
                    spec.path = Some(s);
                }
                "version" => {
                    if !is_valid_semver_req(&s) {
                        return Err(format!(
                            "`nux.toml` line {line_no}: dependency `{pkg}.version` `{s}` is not a valid SemVer requirement"
                        ));
                    }
                    spec.version = Some(s);
                }
                "sha256" => {
                    if !is_lowercase_sha256_hex(&s) {
                        return Err(format!(
                            "`nux.toml` line {line_no}: dependency `{pkg}.sha256` must be 64 lowercase hex characters"
                        ));
                    }
                    spec.sha256 = Some(s);
                }
                other => {
                    return Err(format!(
                        "`nux.toml` line {line_no}: unknown key `{other}` in dependency `{pkg}` (expected `path`, `version`, or `sha256`)"
                    ));
                }
            }
        }
        if spec.path.is_none() && spec.version.is_none() {
            return Err(format!(
                "`nux.toml` line {line_no}: dependency `{pkg}` must specify at least `path` or `version`"
            ));
        }
        return Ok(spec);
    }

    let s = parse_toml_string(raw_val, line_no)?;
    if s.trim().is_empty() {
        return Err(format!(
            "`nux.toml` line {line_no}: dependency `{pkg}` must not be empty"
        ));
    }
    if s.starts_with('.') || s.contains('/') {
        return Ok(DependencySpec {
            path: Some(s),
            version: None,
            sha256: None,
        });
    }
    if is_valid_semver_req(&s) {
        return Ok(DependencySpec {
            path: None,
            version: Some(s),
            sha256: None,
        });
    }
    Err(format!(
        "`nux.toml` line {line_no}: dependency `{pkg}` value `{s}` must be a relative path (e.g. `./libs/kit`), a SemVer requirement (e.g. `^1.0.0`), or an inline table"
    ))
}

/// Parses a `[modules]` value: either an inline table `{ web = "...", apple = "..." }`
/// (at least one target required) or a string entrypoint shorthand (bound to `web`).
fn parse_host_module_config(
    tag: &str,
    raw_val: &str,
    line_no: usize,
) -> Result<HostModuleConfig, String> {
    if raw_val.starts_with('{') && raw_val.ends_with('}') {
        let inner = raw_val
            .get(1..raw_val.len().saturating_sub(1))
            .unwrap_or("")
            .trim();
        if inner.is_empty() {
            return Err(format!(
                "`nux.toml` line {line_no}: module `{tag}` must declare at least `web` or `apple`"
            ));
        }
        let mut module = HostModuleConfig::default();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for entry in split_inline_table_entries(inner, line_no)? {
            let (parts, val) = split_key_value(entry, line_no)?;
            let [target] = parts.as_slice() else {
                return Err(format!(
                    "`nux.toml` line {line_no}: nested keys are not supported in module `{tag}`"
                ));
            };
            if !seen.insert(target.clone()) {
                return Err(format!(
                    "`nux.toml` line {line_no}: duplicate target `{target}` in module `{tag}`"
                ));
            }
            let path = parse_toml_string(val, line_no)?;
            if path.trim().is_empty() {
                return Err(format!(
                    "`nux.toml` line {line_no}: module `{tag}.{target}` must not be empty"
                ));
            }
            match target.as_str() {
                "web" => module.web = Some(path),
                "apple" => module.apple = Some(path),
                other => {
                    return Err(format!(
                        "`nux.toml` line {line_no}: unknown target `{other}` in module `{tag}` (expected `web` or `apple`)"
                    ));
                }
            }
        }
        return Ok(module);
    }
    let web = parse_toml_string(raw_val, line_no)?;
    if web.trim().is_empty() {
        return Err(format!(
            "`nux.toml` line {line_no}: module `{tag}` entrypoint must not be empty"
        ));
    }
    Ok(HostModuleConfig { web: Some(web), apple: None })
}

/// Splits comma-separated `key = value` entries inside a TOML inline table,
/// respecting quoted strings, nested `{ ... }` tables, and `[ ... ]` arrays
/// while rejecting empty/trailing-comma items per TOML 1.0.
fn split_inline_table_entries(inner: &str, line_no: usize) -> Result<Vec<&str>, String> {
    let mut entries = Vec::new();
    let mut start = 0usize;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    let mut brace_depth: usize = 0;
    let mut bracket_depth: usize = 0;
    for (idx, ch) in inner.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '{' => brace_depth = brace_depth.saturating_add(1),
                '}' => {
                    if brace_depth == 0 {
                        return Err(format!(
                            "`nux.toml` line {line_no}: unexpected `}}` in inline table"
                        ));
                    }
                    brace_depth = brace_depth.saturating_sub(1);
                }
                '[' => bracket_depth = bracket_depth.saturating_add(1),
                ']' => {
                    if bracket_depth == 0 {
                        return Err(format!(
                            "`nux.toml` line {line_no}: unexpected `]` in inline table"
                        ));
                    }
                    bracket_depth = bracket_depth.saturating_sub(1);
                }
                ',' if brace_depth == 0 && bracket_depth == 0 => {
                    let part = inner.get(start..idx).unwrap_or("").trim();
                    if part.is_empty() {
                        return Err(format!(
                            "`nux.toml` line {line_no}: empty entry in inline table"
                        ));
                    }
                    entries.push(part);
                    start = idx.saturating_add(1);
                }
                _ => {}
            }
        }
    }
    if brace_depth != 0 {
        return Err(format!(
            "`nux.toml` line {line_no}: unterminated nested inline table"
        ));
    }
    if bracket_depth != 0 {
        return Err(format!(
            "`nux.toml` line {line_no}: unterminated array in inline table"
        ));
    }
    let tail = inner.get(start..).unwrap_or("").trim();
    if tail.is_empty() {
        return Err(format!(
            "`nux.toml` line {line_no}: trailing comma in inline table"
        ));
    }
    entries.push(tail);
    Ok(entries)
}

/// Tracks nested `[...]` and `{...}` balance outside quoted strings in `raw`,
/// rejecting mismatched closing delimiters or trailing tokens after closing.
fn delimiter_balance(raw: &str, line_no: usize) -> Result<usize, String> {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    let mut stack: Vec<char> = Vec::new();
    let mut closed = false;
    for ch in raw.chars() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            if closed && !ch.is_whitespace() {
                return Err(format!(
                    "`nux.toml` line {line_no}: unexpected token after closing delimiter"
                ));
            }
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '[' => stack.push(']'),
                '{' => stack.push('}'),
                ']' | '}' => {
                    if stack.pop() != Some(ch) {
                        return Err(format!(
                            "`nux.toml` line {line_no}: unexpected `{ch}`"
                        ));
                    }
                    if stack.is_empty() {
                        closed = true;
                    }
                }
                _ => {}
            }
        }
    }
    Ok(stack.len())
}

/// Parses a TOML 1.0 flat array of strings (supporting single- or multi-line
/// formatting and an optional trailing comma).
fn parse_toml_string_array(raw: &str, line_no: usize) -> Result<Vec<String>, String> {
    let Some(inner) = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Err(format!(
            "`nux.toml` line {line_no}: expected string array `[...]`, found `{raw}`"
        ));
    };
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in trimmed.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                ',' => {
                    let part = trimmed.get(start..idx).unwrap_or("").trim();
                    if part.is_empty() {
                        return Err(format!(
                            "`nux.toml` line {line_no}: empty item in array"
                        ));
                    }
                    out.push(parse_toml_string(part, line_no)?);
                    start = idx.saturating_add(1);
                }
                _ => {}
            }
        }
    }
    let tail = trimmed.get(start..).unwrap_or("").trim();
    if !tail.is_empty() {
        out.push(parse_toml_string(tail, line_no)?);
    }
    Ok(out)
}

fn render_targets_array(ordered: &[&str]) -> String {
    if ordered.is_empty() {
        return "[]".to_owned();
    }
    let items: Vec<String> = ordered.iter().map(|pair| format!("\"{pair}\"")).collect();
    format!("[{}]", items.join(", "))
}

/// Surgically edits `[app].targets` in `nux.toml` while keeping
/// comments, formatting, and all other keys and sections byte-for-byte.
///
/// Returns `Ok(None)` when the file already declares the exact canonical
/// `next` targets (idempotent retry). Returns `Err(TargetsEditError::Changed)`
/// when the current `targets` in `text` no longer match `read`.
pub fn edit_project_config_targets(
    text: Option<&str>,
    read: Option<&[String]>,
    next: &[String],
) -> Result<Option<String>, TargetsEditError> {
    let ordered = validate_and_order_targets(next).map_err(TargetsEditError::Invalid)?;
    let rendered = render_targets_array(&ordered);
    let wanted: Vec<String> = ordered.iter().map(|pair| (*pair).to_owned()).collect();

    let Some(raw) = text else {
        if read.is_some() {
            return Err(TargetsEditError::Changed);
        }
        return Ok(Some(format!("[app]\ntargets = {rendered}\n")));
    };

    let cfg = parse_project_config(raw).map_err(TargetsEditError::Unwritable)?;
    if cfg.kind == ProjectKind::Lib {
        return Err(TargetsEditError::Unwritable(
            "cannot set `targets` on a `[lib]` package manifest".to_owned(),
        ));
    }
    let same_target_set = |actual: Option<&[String]>| -> bool {
        let Some(actual) = actual else {
            return false;
        };
        if actual.len() != wanted.len() {
            return false;
        }
        let actual_set: BTreeSet<&str> = actual.iter().map(String::as_str).collect();
        let wanted_set: BTreeSet<&str> = wanted.iter().map(String::as_str).collect();
        actual_set == wanted_set
    };
    if same_target_set(cfg.targets.as_deref()) {
        return Ok(None);
    }
    if cfg.targets.as_deref() != read {
        return Err(TargetsEditError::Changed);
    }

    let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let rewritten = rewrite_targets_in_toml(raw, &ordered, &rendered, nl)?;
    if rewritten == raw {
        return Ok(None);
    }
    let verified = parse_project_config(&rewritten).map_err(TargetsEditError::Unwritable)?;
    if !same_target_set(verified.targets.as_deref()) {
        return Err(TargetsEditError::Unwritable(
            "failed to verify rewritten `nux.toml` targets".to_owned(),
        ));
    }
    Ok(Some(rewritten))
}

struct RawLineSpan<'a> {
    line_no: usize,
    start: usize,
    full_end: usize,
    content: &'a str,
}

fn raw_line_spans(text: &str) -> Vec<RawLineSpan<'_>> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    let mut line_no = 1usize;
    while pos < bytes.len() {
        let start = pos;
        while pos < bytes.len() && bytes.get(pos) != Some(&b'\n') {
            pos = pos.saturating_add(1);
        }
        let mut content_end = pos;
        if content_end > start && bytes.get(content_end.saturating_sub(1)) == Some(&b'\r') {
            content_end = content_end.saturating_sub(1);
        }
        let full_end = if pos < bytes.len() {
            pos = pos.saturating_add(1);
            pos
        } else {
            pos
        };
        out.push(RawLineSpan {
            line_no,
            start,
            full_end,
            content: text.get(start..content_end).unwrap_or(""),
        });
        line_no = line_no.saturating_add(1);
    }
    out
}

/// Finds the byte offset of the first `=` outside quotes in `line`.
fn find_eq_outside_quotes(line: &str) -> Option<usize> {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '=' => return Some(idx),
                _ => {}
            }
        }
    }
    None
}

/// Finds the byte offset (within `slice`) of the matching closing delimiter
/// (`]` for `[` or `}` for `{`) starting at byte 0, skipping strings and `#` comments.
fn find_delimiter_close_offset(slice: &str, open: char, close: char) -> Option<usize> {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    let mut in_comment = false;
    let mut depth: usize = 0;
    for (idx, ch) in slice.char_indices() {
        if in_comment {
            if ch == '\n' {
                in_comment = false;
            }
            continue;
        }
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else if ch == '#' {
            in_comment = true;
        } else if ch == '"' {
            in_double = true;
        } else if ch == '\'' {
            in_single = true;
        } else if ch == open {
            depth = depth.saturating_add(1);
        } else if ch == close {
            if depth == 0 {
                return None;
            }
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(idx.saturating_add(1));
            }
        }
    }
    None
}

/// Returns `true` when `slice` contains a `#` comment outside quoted strings.
fn contains_comment_outside_quotes(slice: &str) -> bool {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for ch in slice.chars() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '#' => return true,
                _ => {}
            }
        }
    }
    false
}

/// Rewrites an existing `targets` array literal `[...]`, preserving standalone
/// and retained-item `#` comments when the original array contains comments.
fn rewrite_array_literal_preserving_comments(
    old_array: &str,
    ordered: &[&str],
    rendered: &str,
    nl: &str,
) -> Result<String, TargetsEditError> {
    if !contains_comment_outside_quotes(old_array) || !old_array.contains('\n') {
        return Ok(rendered.to_owned());
    }
    let Some(inner) = old_array.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Ok(rendered.to_owned());
    };
    let wanted_set: BTreeSet<&str> = ordered.iter().copied().collect();
    let mut retained: BTreeSet<String> = BTreeSet::new();
    let lines: Vec<&str> = inner.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line)).collect();
    let mut out_lines: Vec<String> = Vec::with_capacity(lines.len().saturating_add(ordered.len()));
    let mut item_indent: Option<String> = None;
    let mut closing_indent = String::new();

    for (line_idx, raw_line) in lines.iter().enumerate() {
        let is_first = line_idx == 0;
        let is_last = line_idx.saturating_add(1) == lines.len();
        if is_last && raw_line.trim().is_empty() {
            closing_indent = (*raw_line).to_owned();
            continue;
        }
        let code = strip_comment(raw_line, line_idx.saturating_add(1))
            .map_err(TargetsEditError::Unwritable)?;
        let trimmed_code = code.trim();
        if trimmed_code.is_empty() {
            if !is_first || !raw_line.trim().is_empty() {
                out_lines.push((*raw_line).to_owned());
            }
            continue;
        }
        let line_items = split_line_string_items(trimmed_code, line_idx.saturating_add(1))
            .map_err(TargetsEditError::Unwritable)?;
        if item_indent.is_none() {
            let ws_len = raw_line.len().saturating_sub(raw_line.trim_start().len());
            item_indent = Some(raw_line.get(..ws_len).unwrap_or("  ").to_owned());
        }
        let code_trimmed_end = code.trim_end();
        let comment_tail = raw_line.get(code_trimmed_end.len()..).unwrap_or("");
        if line_items.len() == 1 {
            if let Some(parsed_item) = line_items.first() {
                if wanted_set.contains(parsed_item.as_str()) {
                    retained.insert(parsed_item.clone());
                    if trimmed_code.ends_with(',') {
                        out_lines.push((*raw_line).to_owned());
                    } else {
                        out_lines.push(format!("{code_trimmed_end},{comment_tail}"));
                    }
                } else if !comment_tail.trim().is_empty() {
                    let ws_len = raw_line.len().saturating_sub(raw_line.trim_start().len());
                    let lead_ws = raw_line.get(..ws_len).unwrap_or("");
                    out_lines.push(format!("{lead_ws}{}", comment_tail.trim_start()));
                }
            }
        } else {
            let ws_len = raw_line.len().saturating_sub(raw_line.trim_start().len());
            let lead_ws = raw_line.get(..ws_len).unwrap_or("");
            let kept: Vec<String> = line_items
                .into_iter()
                .filter(|item| wanted_set.contains(item.as_str()))
                .inspect(|item| {
                    retained.insert(item.clone());
                })
                .map(|item| format!("\"{item}\""))
                .collect();
            if !kept.is_empty() {
                out_lines.push(format!("{lead_ws}{},{comment_tail}", kept.join(", ")));
            } else if !comment_tail.trim().is_empty() {
                out_lines.push(format!("{lead_ws}{}", comment_tail.trim_start()));
            }
        }
    }

    let indent = item_indent.unwrap_or_else(|| "  ".to_owned());
    for pair in ordered {
        if !retained.contains(*pair) {
            out_lines.push(format!("{indent}\"{pair}\","));
        }
    }

    let mut out = String::from("[");
    if let Some(first) = lines.first()
        && !first.trim().is_empty()
        && strip_comment(first, 1).is_ok_and(|c| c.trim().is_empty())
    {
        // Keep an inline comment right after `[` on the opening line.
        if let Some(first_kept) = out_lines.first()
            && first_kept == first
        {
            out.push_str(first_kept);
            out.push_str(nl);
            for line in out_lines.iter().skip(1) {
                out.push_str(line);
                out.push_str(nl);
            }
            out.push_str(&closing_indent);
            out.push(']');
            return Ok(out);
        }
    }
    out.push_str(nl);
    for line in &out_lines {
        out.push_str(line);
        out.push_str(nl);
    }
    out.push_str(&closing_indent);
    out.push(']');
    Ok(out)
}

/// Parses one or more comma-separated TOML string literals on a single line of
/// a multiline array (allowing an optional trailing comma).
fn split_line_string_items(trimmed_code: &str, line_no: usize) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in trimmed_code.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                ',' => {
                    let part = trimmed_code.get(start..idx).unwrap_or("").trim();
                    if part.is_empty() {
                        return Err(format!("`nux.toml` line {line_no}: empty item in array"));
                    }
                    out.push(parse_toml_string(part, line_no)?);
                    start = idx.saturating_add(1);
                }
                _ => {}
            }
        }
    }
    let tail = trimmed_code.get(start..).unwrap_or("").trim();
    if !tail.is_empty() {
        out.push(parse_toml_string(tail, line_no)?);
    }
    Ok(out)
}

fn rewrite_targets_in_toml(
    raw: &str,
    ordered: &[&str],
    rendered: &str,
    nl: &str,
) -> Result<String, TargetsEditError> {
    let spans = raw_line_spans(raw);
    let mut current: Option<Section> = None;
    let mut exp_header_end: Option<usize> = None;
    let mut exp_last_entry_end: Option<usize> = None;
    let mut dotted_exp_last_end: Option<usize> = None;
    let mut exp_inline_span: Option<(usize, usize)> = None;
    let mut targets_val_span: Option<(usize, usize)> = None;

    let mut idx = 0usize;
    while let Some(span) = spans.get(idx) {
        let code = strip_comment(span.content, span.line_no)
            .map_err(TargetsEditError::Unwritable)?;
        let trimmed = code.trim();
        if trimmed.is_empty() {
            idx = idx.saturating_add(1);
            continue;
        }
        if let Some(inner) = trimmed.strip_prefix('[') {
            if let Some(header) = inner.strip_suffix(']') {
                let parts = parse_dotted_key(header.trim(), span.line_no)
                    .map_err(TargetsEditError::Unwritable)?;
                if let Some(name) = parts.first() {
                    let sec = parse_section_name(name, span.line_no)
                        .map_err(TargetsEditError::Unwritable)?;
                    current = Some(sec);
                    if sec == Section::App {
                        exp_header_end = Some(span.full_end);
                    }
                }
            }
            idx = idx.saturating_add(1);
            continue;
        }

        let (key_parts, raw_val_head) =
            split_key_value(trimmed, span.line_no).map_err(TargetsEditError::Unwritable)?;
        let mut entry_end_idx = idx;
        if raw_val_head.starts_with('[') || raw_val_head.starts_with('{') {
            let mut acc = raw_val_head.to_owned();
            let mut balance = delimiter_balance(&acc, span.line_no)
                .map_err(TargetsEditError::Unwritable)?;
            while balance > 0 {
                entry_end_idx = entry_end_idx.saturating_add(1);
                let Some(next_span) = spans.get(entry_end_idx) else {
                    return Err(TargetsEditError::Unwritable(
                        "unterminated array or inline table in `nux.toml`".to_owned(),
                    ));
                };
                let next_code = strip_comment(next_span.content, next_span.line_no)
                    .map_err(TargetsEditError::Unwritable)?
                    .trim();
                if !next_code.is_empty() {
                    acc.push(' ');
                    acc.push_str(next_code);
                    balance = delimiter_balance(&acc, next_span.line_no)
                        .map_err(TargetsEditError::Unwritable)?;
                }
            }
        }
        let entry_full_end = spans
            .get(entry_end_idx)
            .map_or(span.full_end, |s| s.full_end);

        if current.is_none()
            && key_parts.as_slice() == ["app"]
            && raw_val_head.starts_with('{')
        {
            if let Some(eq_rel) = find_eq_outside_quotes(code) {
                let after_eq = code.get(eq_rel.saturating_add(1)..).unwrap_or("");
                let ws_len = after_eq.len().saturating_sub(after_eq.trim_start().len());
                let open_abs = span
                    .start
                    .saturating_add(eq_rel)
                    .saturating_add(1)
                    .saturating_add(ws_len);
                let tail = raw.get(open_abs..).unwrap_or("");
                if let Some(close_rel) = find_delimiter_close_offset(tail, '{', '}') {
                    exp_inline_span = Some((open_abs, open_abs.saturating_add(close_rel)));
                }
            }
            idx = entry_end_idx.saturating_add(1);
            continue;
        }

        let is_exp_targets = matches!(
            (current, key_parts.as_slice()),
            (Some(Section::App), [k]) if k == "targets"
        ) || matches!(
            (current, key_parts.as_slice()),
            (None, [sec, k]) if sec == "app" && k == "targets"
        );

        if is_exp_targets && let Some(eq_rel) = find_eq_outside_quotes(code) {
            let after_eq = code.get(eq_rel.saturating_add(1)..).unwrap_or("");
            let ws_len = after_eq.len().saturating_sub(after_eq.trim_start().len());
            let val_start = span
                .start
                .saturating_add(eq_rel)
                .saturating_add(1)
                .saturating_add(ws_len);
            let tail = raw.get(val_start..).unwrap_or("");
            if let Some(close_rel) = find_delimiter_close_offset(tail, '[', ']') {
                targets_val_span = Some((val_start, val_start.saturating_add(close_rel)));
            }
        }

        if current == Some(Section::App) {
            exp_last_entry_end = Some(entry_full_end);
        } else if current.is_none() && key_parts.first().map(String::as_str) == Some("app") {
            dotted_exp_last_end = Some(entry_full_end);
        }

        idx = entry_end_idx.saturating_add(1);
    }

    if let Some((start, end)) = targets_val_span {
        let old_array = raw.get(start..end).unwrap_or("[]");
        let replacement =
            rewrite_array_literal_preserving_comments(old_array, ordered, rendered, nl)?;
        let mut out = String::with_capacity(raw.len().saturating_add(replacement.len()));
        out.push_str(raw.get(..start).unwrap_or(""));
        out.push_str(&replacement);
        out.push_str(raw.get(end..).unwrap_or(""));
        return Ok(out);
    }

    if let Some((open_abs, close_abs)) = exp_inline_span {
        let table = raw.get(open_abs..close_abs).unwrap_or("{}");
        let rewritten_table = rewrite_inline_experience_targets(table, ordered, rendered, nl)?;
        let mut out = String::with_capacity(raw.len().saturating_add(rewritten_table.len()).saturating_add(16));
        out.push_str(raw.get(..open_abs).unwrap_or(""));
        out.push_str(&rewritten_table);
        out.push_str(raw.get(close_abs..).unwrap_or(""));
        return Ok(out);
    }

    if let Some(insert_at) = exp_last_entry_end.or(exp_header_end) {
        let prefix = raw.get(..insert_at).unwrap_or("");
        let suffix = raw.get(insert_at..).unwrap_or("");
        let needs_leading_nl = !prefix.is_empty() && !prefix.ends_with('\n');
        let mut out = String::with_capacity(raw.len().saturating_add(rendered.len()).saturating_add(24));
        out.push_str(prefix);
        if needs_leading_nl {
            out.push_str(nl);
        }
        out.push_str("targets = ");
        out.push_str(rendered);
        out.push_str(nl);
        out.push_str(suffix);
        return Ok(out);
    }

    if let Some(insert_at) = dotted_exp_last_end {
        let prefix = raw.get(..insert_at).unwrap_or("");
        let suffix = raw.get(insert_at..).unwrap_or("");
        let needs_leading_nl = !prefix.is_empty() && !prefix.ends_with('\n');
        let mut out = String::with_capacity(raw.len().saturating_add(rendered.len()).saturating_add(36));
        out.push_str(prefix);
        if needs_leading_nl {
            out.push_str(nl);
        }
        out.push_str("app.targets = ");
        out.push_str(rendered);
        out.push_str(nl);
        out.push_str(suffix);
        return Ok(out);
    }

    let mut out = String::with_capacity(raw.len().saturating_add(rendered.len()).saturating_add(36));
    out.push_str(raw);
    if !raw.is_empty() && !raw.ends_with('\n') {
        out.push_str(nl);
    }
    if !raw.trim().is_empty() && !out.ends_with("\n\n") && !out.ends_with("\r\n\r\n") {
        out.push_str(nl);
    }
    out.push_str("[app]");
    out.push_str(nl);
    out.push_str("targets = ");
    out.push_str(rendered);
    out.push_str(nl);
    Ok(out)
}

fn rewrite_inline_experience_targets(
    table: &str,
    ordered: &[&str],
    rendered: &str,
    nl: &str,
) -> Result<String, TargetsEditError> {
    let Some(inner_raw) = table.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
        return Err(TargetsEditError::Unwritable(
            "malformed inline `experience` table".to_owned(),
        ));
    };
    let inner_trimmed = inner_raw.trim();
    if inner_trimmed.is_empty() {
        return Ok(format!("{{ targets = {rendered} }}"));
    }
    // Locate any existing `targets` entry inside `{ ... }` with exact offsets.
    let mut start = 0usize;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    let mut in_comment = false;
    let mut brace_depth: usize = 0;
    let mut bracket_depth: usize = 0;
    let mut segments: Vec<(usize, usize)> = Vec::new();
    for (idx, ch) in inner_raw.char_indices() {
        if in_comment {
            if ch == '\n' {
                in_comment = false;
            }
            continue;
        }
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '#' => in_comment = true,
                '"' => in_double = true,
                '\'' => in_single = true,
                '{' => brace_depth = brace_depth.saturating_add(1),
                '}' => brace_depth = brace_depth.saturating_sub(1),
                '[' => bracket_depth = bracket_depth.saturating_add(1),
                ']' => bracket_depth = bracket_depth.saturating_sub(1),
                ',' if brace_depth == 0 && bracket_depth == 0 => {
                    segments.push((start, idx));
                    start = idx.saturating_add(1);
                }
                _ => {}
            }
        }
    }
    segments.push((start, inner_raw.len()));

    for (seg_start, seg_end) in &segments {
        let seg = inner_raw.get(*seg_start..*seg_end).unwrap_or("");
        let first_code_line = seg
            .lines()
            .filter_map(|line| strip_comment(line, 1).ok())
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("");
        let (parts, _) =
            split_key_value(first_code_line, 1).map_err(TargetsEditError::Unwritable)?;
        if parts.as_slice() == ["targets"] && let Some(eq_rel) = find_eq_outside_quotes(seg) {
            let after_eq = seg.get(eq_rel.saturating_add(1)..).unwrap_or("");
            let ws_lead = after_eq.len().saturating_sub(after_eq.trim_start().len());
            let val_start = seg_start
                .saturating_add(eq_rel)
                .saturating_add(1)
                .saturating_add(ws_lead);
            let tail = inner_raw.get(val_start..*seg_end).unwrap_or("");
            if let Some(close_rel) = find_delimiter_close_offset(tail, '[', ']') {
                let val_end = val_start.saturating_add(close_rel);
                let old_array = inner_raw.get(val_start..val_end).unwrap_or("[]");
                let replacement =
                    rewrite_array_literal_preserving_comments(old_array, ordered, rendered, nl)?;
                let mut out = String::with_capacity(table.len().saturating_add(replacement.len()));
                out.push('{');
                out.push_str(inner_raw.get(..val_start).unwrap_or(""));
                out.push_str(&replacement);
                out.push_str(inner_raw.get(val_end..).unwrap_or(""));
                out.push('}');
                return Ok(out);
            }
        }
    }

    let trimmed_end = inner_raw.trim_end();
    let trailing_ws = inner_raw.get(trimmed_end.len()..).unwrap_or("");
    Ok(format!("{{{trimmed_end}, targets = {rendered}{trailing_ws}}}"))
}

fn is_valid_env_var_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Strips a `#` comment lying outside basic (`"..."`) or literal (`'...'`) strings.
fn strip_comment(line: &str, line_no: usize) -> Result<&str, String> {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '#' => {
                    return Ok(line.get(..idx).unwrap_or(""));
                }
                _ => {}
            }
        }
    }
    if in_double || in_single {
        return Err(format!(
            "`nux.toml` line {line_no}: unterminated string literal"
        ));
    }
    Ok(line)
}

/// Splits `key = value` at the first `=` outside quotes and parses the dotted key.
fn split_key_value(line: &str, line_no: usize) -> Result<(Vec<String>, &str), String> {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    let mut eq_idx: Option<usize> = None;
    for (idx, ch) in line.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '=' => {
                    eq_idx = Some(idx);
                    break;
                }
                _ => {}
            }
        }
    }
    let Some(eq) = eq_idx else {
        return Err(format!("`nux.toml` line {line_no}: expected `key = value`"));
    };
    let lhs = line.get(..eq).unwrap_or("").trim();
    let rhs = line.get(eq.saturating_add(1)..).unwrap_or("").trim();
    let parts = parse_dotted_key(lhs, line_no)?;
    Ok((parts, rhs))
}

/// Parses a TOML 1.0 bare, quoted, or dotted key (`a.b`, `"a".b`, `'a'`).
fn parse_dotted_key(raw: &str, line_no: usize) -> Result<Vec<String>, String> {
    let mut parts = Vec::new();
    let mut cursor = raw.trim();
    if cursor.is_empty() {
        return Err(format!("`nux.toml` line {line_no}: empty key"));
    }
    loop {
        cursor = cursor.trim_start();
        if cursor.starts_with('"') || cursor.starts_with('\'') {
            let quote = cursor.as_bytes().first().copied().unwrap_or(b'"');
            let mut end_idx = None;
            let mut escaped = false;
            for (idx, ch) in cursor.char_indices().skip(1) {
                if quote == b'"' {
                    if escaped {
                        escaped = false;
                    } else if ch == '\\' {
                        escaped = true;
                    } else if ch == '"' {
                        end_idx = Some(idx);
                        break;
                    }
                } else if ch == '\'' {
                    end_idx = Some(idx);
                    break;
                }
            }
            let Some(end) = end_idx else {
                return Err(format!("`nux.toml` line {line_no}: unterminated quoted key"));
            };
            let token = cursor
                .get(..end.saturating_add(1))
                .ok_or_else(|| format!("`nux.toml` line {line_no}: malformed key"))?;
            parts.push(parse_toml_string(token, line_no)?);
            cursor = cursor.get(end.saturating_add(1)..).unwrap_or("").trim_start();
        } else {
            let end = cursor
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-')))
                .unwrap_or(cursor.len());
            if end == 0 {
                return Err(format!(
                    "`nux.toml` line {line_no}: invalid key `{cursor}`"
                ));
            }
            let bare = cursor
                .get(..end)
                .ok_or_else(|| format!("`nux.toml` line {line_no}: malformed bare key"))?;
            parts.push(bare.to_owned());
            cursor = cursor.get(end..).unwrap_or("").trim_start();
        }
        if cursor.is_empty() {
            return Ok(parts);
        }
        let Some(after_dot) = cursor.strip_prefix('.') else {
            return Err(format!(
                "`nux.toml` line {line_no}: unexpected token `{cursor}` in key"
            ));
        };
        if after_dot.trim().is_empty() {
            return Err(format!(
                "`nux.toml` line {line_no}: trailing `.` in key"
            ));
        }
        cursor = after_dot;
    }
}

/// Parses a TOML 1.0 basic (`"..."`) or literal (`'...'`) string with full
/// TOML escape handling (`\b`, `\t`, `\n`, `\f`, `\r`, `\"`, `\\`, `\uXXXX`,
/// `\UXXXXXXXX`).
fn parse_toml_string(raw: &str, line_no: usize) -> Result<String, String> {
    if let Some(inner) = raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        if inner.contains('\'') || inner.bytes().any(|b| b < 0x20 && b != b'\t' || b == 0x7f) {
            return Err(format!(
                "`nux.toml` line {line_no}: invalid character inside literal string"
            ));
        }
        return Ok(inner.to_owned());
    }
    let Some(inner) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return Err(format!(
            "`nux.toml` line {line_no}: expected quoted string value, found `{raw}`"
        ));
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            let Some(esc) = chars.next() else {
                return Err(format!(
                    "`nux.toml` line {line_no}: trailing backslash in string"
                ));
            };
            match esc {
                'b' => out.push('\u{0008}'),
                't' => out.push('\t'),
                'n' => out.push('\n'),
                'f' => out.push('\u{000C}'),
                'r' => out.push('\r'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'u' => out.push(parse_unicode_escape(&mut chars, 4, line_no)?),
                'U' => out.push(parse_unicode_escape(&mut chars, 8, line_no)?),
                other => {
                    return Err(format!(
                        "`nux.toml` line {line_no}: unsupported escape `\\{other}` in string"
                    ));
                }
            }
        } else if ch == '"' || ((ch as u32) < 0x20 && ch != '\t') || ch as u32 == 0x7f {
            return Err(format!(
                "`nux.toml` line {line_no}: unescaped control character or quote in string"
            ));
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

fn parse_unicode_escape(
    chars: &mut std::str::Chars<'_>,
    digits: usize,
    line_no: usize,
) -> Result<char, String> {
    let mut code: u32 = 0;
    for _ in 0..digits {
        let Some(c) = chars.next() else {
            return Err(format!(
                "`nux.toml` line {line_no}: truncated Unicode escape"
            ));
        };
        let Some(d) = c.to_digit(16) else {
            return Err(format!(
                "`nux.toml` line {line_no}: invalid hex digit `{c}` in Unicode escape"
            ));
        };
        code = code
            .checked_mul(16)
            .and_then(|v| v.checked_add(d))
            .ok_or_else(|| format!("`nux.toml` line {line_no}: Unicode escape overflow"))?;
    }
    char::from_u32(code).ok_or_else(|| {
        format!("`nux.toml` line {line_no}: invalid Unicode scalar U+{code:04X}")
    })
}

/// Parses a standard TOML 1.0 positive decimal integer (supporting single `_`
/// separators between digits and optional leading `+`) within `1..=2^53-1`.
fn parse_toml_positive_int(raw: &str, line_no: usize) -> Result<u64, String> {
    let unsigned = raw.strip_prefix('+').unwrap_or(raw);
    if unsigned.is_empty()
        || unsigned.starts_with('_')
        || unsigned.ends_with('_')
        || unsigned.contains("__")
    {
        return Err(format!(
            "`nux.toml` line {line_no}: expected positive integer, found `{raw}`"
        ));
    }
    if unsigned.len() > 1 && unsigned.starts_with('0') {
        return Err(format!(
            "`nux.toml` line {line_no}: leading zeros are not allowed in integer `{raw}`"
        ));
    }
    let mut value: u64 = 0;
    let mut saw_digit = false;
    for b in unsigned.bytes() {
        if b == b'_' {
            continue;
        }
        if !b.is_ascii_digit() {
            return Err(format!(
                "`nux.toml` line {line_no}: expected positive integer, found `{raw}`"
            ));
        }
        saw_digit = true;
        let digit = u64::from(b.saturating_sub(b'0'));
        value = value
            .checked_mul(10)
            .and_then(|v| v.checked_add(digit))
            .ok_or_else(|| format!("`nux.toml` line {line_no}: integer `{raw}` is out of range"))?;
    }
    if !saw_digit || value == 0 || value > MAX_BUNDLE_VERSION {
        return Err(format!(
            "`nux.toml` line {line_no}: `version` must be in 1..={MAX_BUNDLE_VERSION}, found `{raw}`"
        ));
    }
    Ok(value)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_complete_app_nux_toml_including_standard_toml_features() {
        let raw = r#"
# Standalone app manifest
[app]
name = "acme/onboarding"
root = "\u0061pp"
host = "nuxie/workspace@1"
bundle_id = "com.acme.onboarding" # comment with "quotes"
platform = "standalone"
version = 1_000

[dependencies]
"acme/kit" = "./libs/acme"
revenuecat = { path = './vendor/rc', version = "^1.2.0" }
"workspace/drafts" = "^1.0.0"

[signing]
key_env = "NUX_SIGNING_KEY"
key_id = "acme-prod-2026"
"#;
        let cfg = parse_project_config(raw).expect("valid nux.toml");
        assert_eq!(cfg.kind, ProjectKind::App);
        assert_eq!(cfg.name.as_deref(), Some("acme/onboarding"));
        assert_eq!(cfg.host.as_deref(), Some("nuxie/workspace@1"));
        assert_eq!(cfg.root.as_deref(), Some("app"));
        assert_eq!(cfg.bundle_id.as_deref(), Some("com.acme.onboarding"));
        assert_eq!(cfg.platform, Some(TargetPlatform::Standalone));
        assert_eq!(cfg.version, Some(1_000));
        assert_eq!(
            cfg.dependencies.get("acme/kit"),
            Some(&DependencySpec {
                path: Some("./libs/acme".to_owned()),
                version: None,
                sha256: None,
            })
        );
        assert_eq!(
            cfg.dependencies.get("revenuecat"),
            Some(&DependencySpec {
                path: Some("./vendor/rc".to_owned()),
                version: Some("^1.2.0".to_owned()),
                sha256: None,
            })
        );
        assert_eq!(
            cfg.dependencies.get("workspace/drafts"),
            Some(&DependencySpec {
                path: None,
                version: Some("^1.0.0".to_owned()),
                sha256: None,
            })
        );
        assert_eq!(cfg.signing_key_env.as_deref(), Some("NUX_SIGNING_KEY"));
        assert_eq!(cfg.signing_key_id.as_deref(), Some("acme-prod-2026"));

        let dotted = "app.root = \"\\U00000061pp\"\napp.version = +42\n";
        let cfg2 = parse_project_config(dotted).expect("dotted TOML");
        assert_eq!(cfg2.root.as_deref(), Some("app"));
        assert_eq!(cfg2.version, Some(42));

        let inline = "app = { root = \"main\", platform = \"standalone\", version = \"1.0.0\", bundle_version = 7 }\nsigning = { key_env = \"K\", key_id = \"k1\" }\n";
        let cfg3 = parse_project_config(inline).expect("inline table TOML");
        assert_eq!(cfg3.root.as_deref(), Some("main"));
        assert_eq!(cfg3.platform, Some(TargetPlatform::Standalone));
        assert_eq!(cfg3.package_version.as_deref(), Some("1.0.0"));
        assert_eq!(cfg3.version, Some(7));
        assert_eq!(cfg3.signing_key_env.as_deref(), Some("K"));
        assert_eq!(cfg3.signing_key_id.as_deref(), Some("k1"));
    }

    #[test]
    fn parses_lib_manifest_with_exports_dependencies_and_host_contract() {
        let sha = "a".repeat(64);
        let raw = format!(
            r#"
[lib]
name = "workspace/ui"
version = "1.2.3-rc.1"
host = "nuxie/workspace@1"

[dependencies]
"acme/math" = {{ path = "../math", version = "^1.0.0", sha256 = "{sha}" }}

[exports]
"." = "main.pr"
"easing" = "./src/easing.pr"
"#
        );
        let cfg = parse_project_config(&raw).expect("valid lib nux.toml");
        assert_eq!(cfg.kind, ProjectKind::Lib);
        assert_eq!(cfg.name.as_deref(), Some("workspace/ui"));
        assert_eq!(cfg.package_version.as_deref(), Some("1.2.3-rc.1"));
        assert_eq!(cfg.host.as_deref(), Some("nuxie/workspace@1"));
        let exports = cfg.exports.as_ref().expect("explicit exports");
        assert_eq!(exports.get(".").map(String::as_str), Some("main.pr"));
        assert_eq!(
            exports.get("easing").map(String::as_str),
            Some("src/easing.pr")
        );
        assert_eq!(
            cfg.dependencies.get("acme/math"),
            Some(&DependencySpec {
                path: Some("../math".to_owned()),
                version: Some("^1.0.0".to_owned()),
                sha256: Some(sha),
            })
        );

        // Portable pure library omits `host` and `[exports]` (`None` = implicit exports).
        let pure = "[lib]\nname = \"panelkit\"\nversion = \"0.1.0\"\n";
        let pure_cfg = parse_project_config(pure).expect("pure lib");
        assert_eq!(pure_cfg.kind, ProjectKind::Lib);
        assert_eq!(pure_cfg.host, None);
        assert_eq!(pure_cfg.exports, None);

        // Explicitly empty `[exports]` is preserved as `Some(empty)` (zero public exports).
        let empty_exports = "[lib]\nname = \"panelkit\"\nversion = \"0.1.0\"\n[exports]\n";
        let empty_cfg = parse_project_config(empty_exports).expect("empty exports lib");
        assert_eq!(empty_cfg.exports, Some(BTreeMap::new()));

        // Prerelease opt-in semantics across comparison ranges.
        assert!(!semver_matches("2.0.0-rc.1", ">=1.0.0, <2.0.0"));
        assert!(!semver_matches("1.5.0-alpha.1", ">=1.0.0, <2.0.0"));
        assert!(semver_matches("1.2.3-alpha.2", ">=1.2.3-alpha.1, <2.0.0"));
        assert!(!semver_matches("1.2.4-alpha.1", ">=1.2.3-alpha.1, <2.0.0"));

        // Mutually exclusive `[app]` + `[lib]`, missing required `[lib]` keys, forbidden sections on `[lib]`.
        assert!(parse_project_config("[app]\nroot = \"main\"\n[lib]\nname = \"a\"\nversion = \"1.0.0\"\n").is_err());
        assert!(parse_project_config("[lib]\nversion = \"1.0.0\"\n").is_err());
        assert!(parse_project_config("[lib]\nname = \"kit\"\n").is_err());
        assert!(parse_project_config("[lib]\nname = \"nux/foo\"\nversion = \"1.0.0\"\n").is_err());
        assert!(parse_project_config("[lib]\nname = \"kit\"\nversion = \"1.0\"\n").is_err());
        assert!(parse_project_config("[lib]\nname = \"kit\"\nversion = \"1.0.0\"\n[capabilities]\nrequired = []\n").is_err());
        assert!(parse_project_config("[lib]\nname = \"kit\"\nversion = \"1.0.0\"\n[signing]\nkey_env = \"K\"\n").is_err());
        assert!(parse_project_config("[app]\nroot = \"main\"\n[exports]\n\".\" = \"main.pr\"\n").is_err());
        assert!(parse_project_config("[lib]\nname = \"kit\"\nversion = \"1.0.0\"\n[exports]\n\"bad.pr\" = \"main.pr\"\n").is_err());
        assert!(parse_project_config("[lib]\nname = \"kit\"\nversion = \"1.0.0\"\n[exports]\n\".\" = \"../escape.pr\"\n").is_err());
    }

    #[test]
    fn evaluates_semver_and_constraints_strictly() {
        assert!(is_valid_semver("0.0.1"));
        assert!(is_valid_semver("1.2.3-alpha.1+build.42"));
        assert!(!is_valid_semver("1.2"));
        assert!(!is_valid_semver("01.2.3"));
        assert!(!is_valid_semver("1.2.3-01"));

        assert!(semver_matches("1.2.3", "^1.0.0"));
        assert!(semver_matches("1.9.9", "^1.2.3"));
        assert!(!semver_matches("2.0.0", "^1.2.3"));
        assert!(!semver_matches("1.2.2", "^1.2.3"));
        assert!(semver_matches("0.2.5", "^0.2.3"));
        assert!(!semver_matches("0.3.0", "^0.2.3"));
        assert!(semver_matches("0.0.3", "^0.0.3"));
        assert!(!semver_matches("0.0.4", "^0.0.3"));
        assert!(semver_matches("1.2.9", "~1.2.3"));
        assert!(!semver_matches("1.3.0", "~1.2.3"));
        assert!(semver_matches("1.5.0", ">=1.0.0, <2.0.0"));
        assert!(!semver_matches("2.0.0", ">=1.0.0, <2.0.0"));
        assert!(semver_matches("1.0.0", "=1.0.0"));
        assert!(semver_matches("1.0.0", "1.0.0"));
    }

    #[test]
    fn rejects_invalid_sections_legacy_sections_duplicates_reserved_names_and_raw_keys() {
        assert!(parse_project_config("\u{feff}[app]\nroot = \"main\"\n").is_err());
        // Legacy `[experience]` and `[libraries]` are removed (zero backwards compatibility).
        assert!(parse_project_config("[experience]\nroot = \"main\"\n").is_err());
        assert!(parse_project_config("[libraries]\n\"acme\" = \"./a\"\n").is_err());
        assert!(parse_project_config("[unknown]\nfoo = \"bar\"\n").is_err());
        assert!(parse_project_config("[app]\nroot = \"a\"\n[app]\n").is_err());
        assert!(parse_project_config("signing.key_env = \"K\"\n[signing]\nkey_id = \"a\"\n").is_err());
        assert!(parse_project_config("[app]\nroot = \"a\"\nroot = \"b\"\n").is_err());
        assert!(parse_project_config("[app]\nversion = 0\n").is_err());
        assert!(parse_project_config("[app]\nversion = -1\n").is_err());
        assert!(parse_project_config("[app]\nversion = 01\n").is_err());
        assert!(parse_project_config("[app]\nversion = 1__0\n").is_err());
        assert!(parse_project_config("[app]\nversion = 9007199254740992\n").is_err());
        assert!(parse_project_config("[app]\nversion = 1\nbundle_version = 2\n").is_err());
        assert!(parse_project_config("[app]\nroot = \"\\uD800\"\n").is_err());
        assert!(parse_project_config("[app]\nhost = \"invalid\"\n").is_err());
        assert!(parse_project_config("[app]\nhost = \"nuxie/workspace@0\"\n").is_err());
        assert!(parse_project_config("[dependencies]\n\"nux\" = \"./a\"\n").is_err());
        assert!(parse_project_config("[dependencies]\n\"nuxie\" = \"./a\"\n").is_err());
        assert!(parse_project_config("[dependencies]\n\"nuxie/person\" = \"./a\"\n").is_err());
        assert!(parse_project_config("[dependencies]\n\"..\" = \"./a\"\n").is_err());
        assert!(parse_project_config("[dependencies]\n\"kit\" = { sha256 = \"bad\" }\n").is_err());
        assert!(parse_project_config("[signing]\nkey_env = \"-----BEGIN PRIVATE KEY-----\"\n").is_err());
        assert!(parse_project_config("[signing]\nkey_id = \"bad/id\"\n").is_err());
    }

    #[test]
    fn normalizes_and_confines_snapshot_dependency_dirs() {
        assert_eq!(normalize_snapshot_dependency_dir("acme", "./libs/acme/").unwrap(), "libs/acme");
        assert_eq!(normalize_snapshot_dependency_dir("acme", "vendor/acme").unwrap(), "vendor/acme");
        assert!(normalize_snapshot_dependency_dir("acme", ".").is_err());
        assert!(normalize_snapshot_dependency_dir("acme", "./").is_err());
        assert!(normalize_snapshot_dependency_dir("acme", "/etc/passwd").is_err());
        assert!(normalize_snapshot_dependency_dir("acme", "../shared").is_err());
        assert!(normalize_snapshot_dependency_dir("acme", "libs/../escape").is_err());
        assert!(normalize_snapshot_dependency_dir("acme", r"libs\acme").is_err());
        assert!(normalize_snapshot_dependency_dir("acme", "C:/libs").is_err());
    }

    #[test]
    fn parses_catalog_budget_host_hatches_and_typed_modules() {
        let raw = r#"
[app]
root = "main"
bundle_id = "ai.nuxie.editor"
platform = "standalone"
catalog = "standalone"
budget = "desktop"

[capabilities]
required = ["nux/app.camera"]

[host]
hatches = true

[dependencies]
"nuxie-kit" = "./libs/nuxie-kit"

[modules]
"nuxie-canvas" = { web = "./modules/web/nuxie-canvas.ts", apple = "NuxieCanvasModule" }
"code-pane" = "./modules/web/code-pane.ts"
"apple-only" = { apple = "AppleHostView" }
"#;
        let cfg = parse_project_config(raw).expect("valid standalone nux.toml");
        assert_eq!(cfg.catalog, Some(CatalogSpec::STANDALONE));
        assert_eq!(cfg.effective_catalog(), CatalogSpec::STANDALONE);
        assert_eq!(cfg.budget, AdmissionBudget::Desktop);
        assert_eq!(cfg.required_capabilities, Some(vec!["nux/app.camera".to_owned()]));
        assert!(cfg.host_hatches);
        assert_eq!(cfg.platform, Some(TargetPlatform::Standalone));
        assert_eq!(
            cfg.modules.get("nuxie-canvas"),
            Some(&HostModuleConfig {
                web: Some("./modules/web/nuxie-canvas.ts".to_owned()),
                apple: Some("NuxieCanvasModule".to_owned()),
            })
        );
        assert_eq!(
            cfg.modules.get("code-pane"),
            Some(&HostModuleConfig {
                web: Some("./modules/web/code-pane.ts".to_owned()),
                apple: None,
            })
        );
        assert_eq!(
            cfg.modules.get("apple-only"),
            Some(&HostModuleConfig {
                web: None,
                apple: Some("AppleHostView".to_owned()),
            })
        );

        let reordered = r#"
[modules]
"nuxie-canvas" = { web = "./canvas.ts" }

[app]
catalog = "standalone"
"#;
        let cfg2 = parse_project_config(reordered).expect("modules before app");
        assert_eq!(cfg2.effective_catalog(), CatalogSpec::STANDALONE);
        assert!(cfg2.modules.contains_key("nuxie-canvas"));

        let inline = "app = { catalog = \"standalone\", budget = \"desktop\" }\nhost = { hatches = true }\nmodules = { \"nuxie-canvas\" = { web = \"./c.ts\", apple = \"CView\" } }\n";
        let cfg3 = parse_project_config(inline).expect("inline modules table");
        assert_eq!(cfg3.effective_catalog(), CatalogSpec::STANDALONE);
        assert_eq!(cfg3.budget, AdmissionBudget::Desktop);
        assert!(cfg3.host_hatches);
        assert!(cfg3.modules.contains_key("nuxie-canvas"));

        let default_cfg = parse_project_config("[app]\nroot = \"main\"\n").expect("default");
        assert_eq!(default_cfg.catalog, None);
        assert_eq!(default_cfg.effective_catalog(), CatalogSpec::HOSTED);
        assert_eq!(default_cfg.budget, AdmissionBudget::Mobile);
        assert!(!default_cfg.host_hatches);

        let standalone_cfg =
            parse_project_config("[app]\nplatform = \"standalone\"\n").expect("standalone");
        assert_eq!(standalone_cfg.effective_catalog(), CatalogSpec::STANDALONE);

        let ws_cfg = parse_project_config(
            "[app]\ncatalog = \"sandboxed\"\nbudget = \"workspace-tool\"\n[capabilities]\nrequired = [\"drafts.read\", \"experiments.read\"]\n",
        )
        .expect("sandboxed");
        assert_eq!(ws_cfg.effective_catalog(), CatalogSpec::SANDBOXED);
        assert_eq!(ws_cfg.budget, AdmissionBudget::WorkspaceTool);
        assert_eq!(
            ws_cfg.required_capabilities,
            Some(vec!["drafts.read".to_owned(), "experiments.read".to_owned()])
        );

        let closed_cfg = parse_project_config("[app]\ncatalog = \"closed\"\n").expect("closed");
        assert_eq!(closed_cfg.effective_catalog(), CatalogSpec::CLOSED);
    }

    #[test]
    fn rejects_legacy_profile_disallowed_host_features_and_invalid_catalog_combinations() {
        assert!(parse_project_config("[app]\nprofile = \"app\"\n").is_err());
        assert!(parse_project_config("[app]\nprofile = \"experience\"\n").is_err());
        assert!(parse_project_config("[app]\ncatalog = \"customer-cloud\"\n").is_err());
        assert!(parse_project_config("[app]\ncatalog = \"editor-panel\"\n").is_err());
        assert!(parse_project_config("[app]\ncatalog = \"workspace-tool\"\n").is_err());

        assert!(parse_project_config("[modules]\n\"nuxie-canvas\" = \"./c.ts\"\n").is_err());
        assert!(parse_project_config("[host]\nhatches = true\n").is_err());
        assert!(parse_project_config("[app]\ncatalog = \"hosted\"\n[modules]\n\"nuxie-canvas\" = \"./c.ts\"\n").is_err());
        assert!(parse_project_config("[app]\ncatalog = \"sandboxed\"\n[modules]\n\"nuxie-canvas\" = \"./c.ts\"\n").is_err());
        assert!(parse_project_config("[app]\ncatalog = \"sandboxed\"\n[host]\nhatches = true\n").is_err());
        assert!(parse_project_config("[app]\ncatalog = \"closed\"\n[host]\nhatches = true\n").is_err());
        assert!(parse_project_config("modules = {}\n").is_err());

        assert!(parse_project_config("[capabilities]\nrequired = [\"InvalidCap\"]\n").is_err());
        assert!(parse_project_config("[capabilities]\nrequired = [\"drafts.read\", \"drafts.read\"]\n").is_err());
        assert!(parse_project_config("[capabilities]\nextra = []\n").is_err());

        assert!(parse_project_config("app = { root = \"main\" }\napp.version = 1\n").is_err());

        assert!(parse_project_config("[app]\ncatalog = \"app\"\n").is_err());
        assert!(parse_project_config("[app]\nbudget = \"huge\"\n").is_err());
        assert!(parse_project_config("[app]\ncatalog = \"standalone\"\n[host]\nhatches = \"yes\"\n").is_err());

        assert!(parse_project_config("[app]\nbudget = \"desktop\"\n").is_err());
        assert!(parse_project_config("[app]\nplatform = \"nuxie\"\nbudget = \"desktop\"\n").is_err());

        assert!(parse_project_config("[app]\ncatalog = \"standalone\"\nplatform = \"nuxie\"\n").is_err());
        assert!(parse_project_config("[app]\ncatalog = \"sandboxed\"\nplatform = \"nuxie\"\n").is_err());
        assert!(parse_project_config("[app]\ncatalog = \"hosted\"\nplatform = \"standalone\"\n").is_err());

        for bad_tag in ["canvas", "Nuxie-Canvas", "1-canvas", "nuxie-", "nuxie--canvas", "-canvas"] {
            let raw = format!("[app]\ncatalog = \"standalone\"\n[modules]\n\"{bad_tag}\" = \"./c.ts\"\n");
            assert!(parse_project_config(&raw).is_err(), "expected tag `{bad_tag}` to be rejected");
        }

        for reserved in ["shader-effect", "shader-paint", "text-motion", "recording-device", "target-device"] {
            let raw = format!("[app]\ncatalog = \"standalone\"\n[modules]\n\"{reserved}\" = \"./c.ts\"\n");
            assert!(parse_project_config(&raw).is_err(), "expected reserved tag `{reserved}` to be rejected");
        }

        assert!(parse_project_config("[app]\ncatalog = \"standalone\"\n[modules]\n\"nuxie-canvas\" = {}\n").is_err());
        assert!(parse_project_config("[app]\ncatalog = \"standalone\"\n[modules]\n\"nuxie-canvas\" = { android = \"X\" }\n").is_err());
        assert!(parse_project_config("[app]\ncatalog = \"standalone\"\n[modules]\n\"nuxie-canvas\" = { web = \"a\", web = \"b\" }\n").is_err());
        assert!(parse_project_config("[app]\ncatalog = \"standalone\"\n[modules]\n\"nuxie-canvas\" = \"\"\n").is_err());
        assert!(parse_project_config("[app]\ncatalog = \"standalone\"\n[modules]\n\"nuxie-canvas\" = { web = \"  \" }\n").is_err());
    }

    #[test]
    fn parses_app_targets_single_multiline_inline_and_dotted() {
        let single = "[app]\ntargets = [\"ios:apple_app_store\", \"web:web\"]\n";
        let cfg = parse_project_config(single).expect("single-line targets");
        assert_eq!(
            cfg.targets,
            Some(vec!["ios:apple_app_store".to_owned(), "web:web".to_owned()])
        );

        let multi = r#"
[app]
root = "entry"
targets = [
  # iOS App Store
  "ios:apple_app_store",
  "android:google_play",
]
"#;
        let cfg2 = parse_project_config(multi).expect("multiline targets");
        assert_eq!(
            cfg2.targets,
            Some(vec![
                "ios:apple_app_store".to_owned(),
                "android:google_play".to_owned(),
            ])
        );
        assert_eq!(folder_root_source(Some(&cfg2)), "entry.pr");
        assert_eq!(folder_root_source(None), "main.pr");

        let empty = "[app]\ntargets = []\n";
        let cfg3 = parse_project_config(empty).expect("explicit empty targets");
        assert_eq!(cfg3.targets, Some(Vec::new()));

        let inline = "app = { root = \"main\", targets = [\"ios:apple_app_store\", \"web:web\"] }\n";
        let cfg4 = parse_project_config(inline).expect("inline targets");
        assert_eq!(
            cfg4.targets,
            Some(vec!["ios:apple_app_store".to_owned(), "web:web".to_owned()])
        );

        let dotted = "app.targets = [\"web:web\"]\n";
        let cfg5 = parse_project_config(dotted).expect("dotted targets");
        assert_eq!(cfg5.targets, Some(vec!["web:web".to_owned()]));

        let inline_multiline = "app = { targets = [\n  # web only initially\n  \"web:web\",\n] }\n";
        let cfg6 = parse_project_config(inline_multiline).expect("multiline array in inline table");
        assert_eq!(cfg6.targets, Some(vec!["web:web".to_owned()]));
    }

    #[test]
    fn preserves_embedded_comments_in_multiline_targets_and_edits_inline_multiline() {
        let pairs = |list: &[&str]| -> Vec<String> { list.iter().map(|s| (*s).to_owned()).collect() };
        let ios = "ios:apple_app_store";
        let android = "android:google_play";
        let web = "web:web";

        let with_comments = "[app]\nroot = \"main\"\ntargets = [\n  # Primary mobile store\n  \"ios:apple_app_store\", # App Store release\n  \"web:web\", # temporary web beta\n]\n\n[dependencies]\n\"acme\" = \"./libs/acme\"\n";
        let edited = edit_project_config_targets(
            Some(with_comments),
            Some(&pairs(&[ios, web])),
            &pairs(&[ios, android]),
        )
        .unwrap()
        .unwrap();
        assert!(edited.contains("# Primary mobile store"), "{edited}");
        assert!(edited.contains("\"ios:apple_app_store\", # App Store release"), "{edited}");
        assert!(edited.contains("\"android:google_play\","), "{edited}");
        assert!(!edited.contains("\"web:web\""), "{edited}");
        assert!(edited.contains("[dependencies]\n\"acme\" = \"./libs/acme\"\n"), "{edited}");
        assert_eq!(
            parse_project_config(&edited).unwrap().targets,
            Some(pairs(&[ios, android]))
        );

        let inline_multiline = "app = { targets = [\n  # keep web comment\n  \"web:web\",\n] }\n";
        let inline_edited = edit_project_config_targets(
            Some(inline_multiline),
            Some(&pairs(&[web])),
            &pairs(&[ios, web]),
        )
        .unwrap()
        .unwrap();
        assert!(inline_edited.contains("# keep web comment"), "{inline_edited}");
        let parsed = parse_project_config(&inline_edited).unwrap();
        assert_eq!(parsed.targets.as_ref().map(Vec::len), Some(2));
        assert!(parsed.targets.as_ref().unwrap().contains(&ios.to_owned()));
        assert!(parsed.targets.as_ref().unwrap().contains(&web.to_owned()));

        assert_eq!(
            edit_project_config_targets(Some(&inline_edited), Some(&pairs(&[web])), &pairs(&[ios, web])),
            Ok(None)
        );

        let multi_per_line = "[app]\ntargets = [\n  # header note\n  \"ios:apple_app_store\", \"web:web\", # pair note\n]\n";
        let multi_edited = edit_project_config_targets(
            Some(multi_per_line),
            Some(&pairs(&[ios, web])),
            &pairs(&[ios, android]),
        )
        .unwrap()
        .unwrap();
        assert!(multi_edited.contains("# header note"), "{multi_edited}");
        assert!(multi_edited.contains("# pair note"), "{multi_edited}");
        assert!(multi_edited.contains("\"ios:apple_app_store\","), "{multi_edited}");
        assert!(multi_edited.contains("\"android:google_play\","), "{multi_edited}");
        assert!(!multi_edited.contains("\"web:web\""), "{multi_edited}");
        assert_eq!(
            parse_project_config(&multi_edited).unwrap().targets,
            Some(pairs(&[ios, android]))
        );
    }

    #[test]
    fn rejects_invalid_or_duplicate_targets() {
        assert!(parse_project_config("[app]\ntargets = [\"ios:google_play\"]\n").is_err());
        assert!(
            parse_project_config(
                "[app]\ntargets = [\"ios:apple_app_store\", \"ios:apple_app_store\"]\n"
            )
            .is_err()
        );
        assert!(parse_project_config("[app]\ntargets = \"ios:apple_app_store\"\n").is_err());
        assert!(parse_project_config("[app]\ntargets = [\"ios:apple_app_store\"\n").is_err());
        assert!(parse_project_config("[app]\ntargets = [, \"web:web\"]\n").is_err());
    }

    #[test]
    fn surgical_targets_editor_preserves_comments_and_sections_and_enforces_cas() {
        let pairs = |list: &[&str]| -> Vec<String> { list.iter().map(|s| (*s).to_owned()).collect() };
        let ios = "ios:apple_app_store";
        let android = "android:google_play";
        let web = "web:web";

        let created = edit_project_config_targets(None, None, &pairs(&[android, ios]))
            .unwrap()
            .unwrap();
        assert_eq!(
            created,
            "[app]\ntargets = [\"ios:apple_app_store\", \"android:google_play\"]\n"
        );
        assert_eq!(
            edit_project_config_targets(None, Some(&pairs(&[ios])), &pairs(&[ios])),
            Err(TargetsEditError::Changed)
        );

        let existing = "# Top comment\n[app]\nroot = \"main\" # keep\nplatform = \"nuxie\"\n\n[dependencies]\n\"acme\" = \"./libs/acme\"\n";
        let added = edit_project_config_targets(Some(existing), None, &pairs(&[web, ios]))
            .unwrap()
            .unwrap();
        assert_eq!(
            added,
            "# Top comment\n[app]\nroot = \"main\" # keep\nplatform = \"nuxie\"\ntargets = [\"ios:apple_app_store\", \"web:web\"]\n\n[dependencies]\n\"acme\" = \"./libs/acme\"\n"
        );

        assert_eq!(
            edit_project_config_targets(Some(&added), None, &pairs(&[ios, web])),
            Ok(None)
        );

        assert_eq!(
            edit_project_config_targets(Some(&added), Some(&pairs(&[ios])), &pairs(&[android])),
            Err(TargetsEditError::Changed)
        );

        let multiline = "[app]\nroot = \"main\"\ntargets = [\n  \"ios:apple_app_store\",\n] # pinned\n\n[dependencies]\n\"acme\" = \"./libs/acme\"\n";
        let replaced = edit_project_config_targets(
            Some(multiline),
            Some(&pairs(&[ios])),
            &pairs(&[android, ios]),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            replaced,
            "[app]\nroot = \"main\"\ntargets = [\"ios:apple_app_store\", \"android:google_play\"] # pinned\n\n[dependencies]\n\"acme\" = \"./libs/acme\"\n"
        );

        let emptied = edit_project_config_targets(
            Some(&replaced),
            Some(&pairs(&[ios, android])),
            &[],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            parse_project_config(&emptied).unwrap().targets,
            Some(Vec::new())
        );

        let inline = "app = { root = \"main\", platform = \"nuxie\" }\n";
        let inline_out = edit_project_config_targets(Some(inline), None, &pairs(&[ios]))
            .unwrap()
            .unwrap();
        assert_eq!(
            parse_project_config(&inline_out).unwrap().targets,
            Some(pairs(&[ios]))
        );
        let inline_updated = edit_project_config_targets(
            Some(&inline_out),
            Some(&pairs(&[ios])),
            &pairs(&[web]),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            parse_project_config(&inline_updated).unwrap().targets,
            Some(pairs(&[web]))
        );

        let dotted = "app.root = \"main\"\n";
        let dotted_out = edit_project_config_targets(Some(dotted), None, &pairs(&[ios]))
            .unwrap()
            .unwrap();
        assert_eq!(
            dotted_out,
            "app.root = \"main\"\napp.targets = [\"ios:apple_app_store\"]\n"
        );
        assert_eq!(
            parse_project_config(&dotted_out).unwrap().targets,
            Some(pairs(&[ios]))
        );

        let deps_only = "[dependencies]\n\"acme\" = \"./libs/acme\"\n";
        let deps_out = edit_project_config_targets(Some(deps_only), None, &pairs(&[web]))
            .unwrap()
            .unwrap();
        assert_eq!(
            deps_out,
            "[dependencies]\n\"acme\" = \"./libs/acme\"\n\n[app]\ntargets = [\"web:web\"]\n"
        );

        // Editing targets on a `[lib]` manifest is refused.
        assert!(matches!(
            edit_project_config_targets(
                Some("[lib]\nname = \"kit\"\nversion = \"1.0.0\"\n"),
                None,
                &pairs(&[ios])
            ),
            Err(TargetsEditError::Unwritable(_))
        ));

        assert!(matches!(
            edit_project_config_targets(Some("[invalid"), None, &pairs(&["ios:google_play"])),
            Err(TargetsEditError::Invalid(_))
        ));
    }

    #[test]
    fn serializes_canonical_project_config_json() {
        let toml = r#"
[app]
name = "acme/panel"
version = "1.0.0"
bundle_version = 42
host = "nuxie/workspace@1"
root = "entry"
bundle_id = "com.acme.panel"
platform = "standalone"
catalog = "standalone"
budget = "desktop"
targets = ["web:web", "macos:direct"]

[capabilities]
required = ["nux/app.camera"]

[host]
hatches = true

[dependencies]
panelkit = { path = "../shared", version = "^1.0.0" }

[modules]
nuxie-canvas = { web = "./canvas.mjs", apple = "CanvasHost" }
mini-view = "./mini.mjs"

[signing]
key_env = "NUX_SIGNING_KEY"
key_id = "acme-2026"
"#;
        let json = parse_project_config_json(toml);
        assert_eq!(
            json,
            concat!(
                r#"{"ok":true,"config":{"kind":"app","name":"acme/panel","packageVersion":"1.0.0","#,
                r#""host":"nuxie/workspace@1","root":"entry","bundleId":"com.acme.panel","#,
                r#""platform":"standalone","catalog":"standalone","effectiveCatalog":"standalone","#,
                r#""budget":"desktop","hostHatches":true,"targets":["web:web","macos:direct"],"#,
                r#""version":42,"requiredCapabilities":["nux/app.camera"],"#,
                r#""dependencies":{"panelkit":{"path":"../shared","version":"^1.0.0","sha256":null}},"#,
                r#""exports":null,"modules":{"mini-view":{"web":"./mini.mjs","apple":null},"#,
                r#""nuxie-canvas":{"web":"./canvas.mjs","apple":"CanvasHost"}},"#,
                r#""signingKeyEnv":"NUX_SIGNING_KEY","signingKeyId":"acme-2026"}}"#
            )
        );

        let err_json = parse_project_config_json("[unknown]\nx = 1\n");
        assert!(err_json.starts_with(r#"{"ok":false,"error":"#), "got {err_json}");
        assert!(err_json.contains("unknown section `[unknown]`"), "got {err_json}");

        let oversized = vec![b' '; MAX_CONFIG_BYTES + 1];
        assert!(
            parse_project_config_bytes(&oversized)
                .unwrap_err()
                .contains("exceeds")
        );
        let oversized_str = " ".repeat(MAX_CONFIG_BYTES + 1);
        let oversized_json = parse_project_config_json(&oversized_str);
        assert!(oversized_json.starts_with(r#"{"ok":false,"error":"#), "got {oversized_json}");
        assert!(oversized_json.contains("exceeds"), "got {oversized_json}");
        assert!(
            parse_project_config_bytes(&[0xff, 0xfe])
                .unwrap_err()
                .contains("UTF-8")
        );
    }
}
