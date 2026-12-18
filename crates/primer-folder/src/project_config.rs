//! Optional `nux.toml` project manifest parser shared across `nux` CLI and
//! hosted Experience Authority compilation.
//!
//! Supported schema (per `specs/standalone-nux-primer-and-signing-spec.md` §1.3):
//!
//! ```toml
//! [experience]
//! root = "main"
//! bundle_id = "com.acme.onboarding"
//! platform = "standalone" # or "nuxie"
//! version = 1
//!
//! [libraries]
//! "acme" = "./libs/acme"
//!
//! [signing]
//! key_env = "NUX_SIGNING_KEY"
//! key_id = "acme-prod-2026"
//! ```

use std::collections::{BTreeMap, BTreeSet};

use primer_compile::library::{
    is_reserved_host_module_tag, is_reserved_package_prefix, is_valid_host_module_tag,
    is_valid_package_prefix,
};

/// Name of the optional manifest file at the root of an Experience folder.
pub const MANIFEST_FILE_NAME: &str = "nux.toml";

/// Maximum accepted size of `nux.toml` (`64 KiB`).
pub const MAX_CONFIG_BYTES: usize = 64 * 1024;

/// Maximum safe JSON integer accepted for `[experience].version` (`2^53 - 1`).
pub const MAX_BUNDLE_VERSION: u64 = 9_007_199_254_740_991;

/// Target platform configured by `[experience].platform` or CLI flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetPlatform {
    Standalone,
    Nuxie,
}

/// Compilation profile configured by `[experience].profile`.
///
/// Customer Experiences default to [`CompileProfile::Experience`], keeping
/// customer-facing language restrictions and plan limits isolated from
/// application targets ([`CompileProfile::App`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CompileProfile {
    #[default]
    Experience,
    App,
}

/// Typed host module entrypoint declaration under `[modules]` (admitted only
/// when `[experience].profile = "app"`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostModuleConfig {
    pub web: Option<String>,
    pub apple: Option<String>,
}

/// Parsed `nux.toml` configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectConfig {
    pub root: Option<String>,
    pub bundle_id: Option<String>,
    pub platform: Option<TargetPlatform>,
    pub profile: CompileProfile,
    pub version: Option<u64>,
    pub libraries: BTreeMap<String, String>,
    pub modules: BTreeMap<String, HostModuleConfig>,
    pub signing_key_env: Option<String>,
    pub signing_key_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Section {
    Experience,
    Libraries,
    Modules,
    Signing,
}

fn parse_section_name(name: &str, line_no: usize) -> Result<Section, String> {
    match name {
        "experience" => Ok(Section::Experience),
        "libraries" => Ok(Section::Libraries),
        "modules" => Ok(Section::Modules),
        "signing" => Ok(Section::Signing),
        other => Err(format!(
            "`nux.toml` line {line_no}: unknown section `[{other}]` (expected `[experience]`, `[libraries]`, `[modules]`, or `[signing]`)"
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

/// Parses `nux.toml` supporting standard TOML 1.0 syntax for the project
/// schema (bare/quoted/dotted keys, basic strings with `\uXXXX`/`\UXXXXXXXX`
/// escapes, literal strings, underscore-separated integers, comments) while
/// rejecting BOMs, duplicate sections/keys, unknown sections/keys, reserved
/// `nux`/`nuxie` library prefixes, and raw key material in `signing.key_env`.
pub fn parse_project_config(text: &str) -> Result<ProjectConfig, String> {
    if text.starts_with('\u{feff}') {
        return Err("`nux.toml` must not start with a UTF-8 BOM".to_owned());
    }
    let mut cfg = ProjectConfig::default();
    let mut current: Option<Section> = None;
    let mut seen_sections: BTreeSet<Section> = BTreeSet::new();
    let mut implicit_sections: BTreeSet<Section> = BTreeSet::new();
    let mut seen_keys: BTreeSet<(Section, String)> = BTreeSet::new();
    let mut saw_modules_section = false;

    for (idx, raw_line) in text.lines().enumerate() {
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
            if section == Section::Modules {
                saw_modules_section = true;
            }
            if implicit_sections.contains(&section) || !seen_sections.insert(section) {
                return Err(format!(
                    "`nux.toml` line {line_no}: duplicate section `[{section_name}]`"
                ));
            }
            current = Some(section);
            continue;
        }

        let (key_parts, raw_val) = split_key_value(line, line_no)?;
        if current.is_none()
            && key_parts.len() == 1
            && raw_val.starts_with('{')
            && raw_val.ends_with('}')
        {
            let Some(section_name) = key_parts.first() else {
                return Err(format!("`nux.toml` line {line_no}: empty inline table key"));
            };
            let section = parse_section_name(section_name, line_no)?;
            if section == Section::Modules {
                saw_modules_section = true;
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
                    apply_section_entry(&mut cfg, section, sub_key, sub_val, line_no)?;
                }
            }
            continue;
        }
        let (section, key) = match (current, key_parts.as_slice()) {
            (Some(sec), [k]) => (sec, k.clone()),
            (None, [sec_name, k]) => {
                let sec = parse_section_name(sec_name, line_no)?;
                if sec == Section::Modules {
                    saw_modules_section = true;
                }
                implicit_sections.insert(sec);
                (sec, k.clone())
            }
            (None, [_]) => {
                return Err(format!(
                    "`nux.toml` line {line_no}: key-value entry must appear under `[experience]`, `[libraries]`, `[modules]`, or `[signing]`"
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

        apply_section_entry(&mut cfg, section, &key, raw_val, line_no)?;
    }

    if (saw_modules_section || !cfg.modules.is_empty()) && cfg.profile != CompileProfile::App {
        return Err(
            "`nux.toml`: `[modules]` requires `[experience].profile = \"app\"`".to_owned(),
        );
    }
    if cfg.profile == CompileProfile::App && cfg.platform == Some(TargetPlatform::Nuxie) {
        return Err(
            "`nux.toml`: `[experience].profile = \"app\"` cannot be combined with `platform = \"nuxie\"`"
                .to_owned(),
        );
    }

    Ok(cfg)
}

/// Normalizes a `[libraries]` directory path for hosted repository snapshots,
/// enforcing strict containment inside a subdirectory of the snapshot root.
///
/// Rejects empty paths, leading `/` or `\`, Windows drive prefixes, `..`
/// traversals, NUL bytes, backslashes, and paths resolving to the snapshot
/// root itself (such as `"."`). Returns a slash-joined relative directory path
/// without leading `./` or trailing `/` (e.g. `"./libs/acme/"` -> `"libs/acme"`).
pub fn normalize_snapshot_library_dir(prefix: &str, raw: &str) -> Result<String, String> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(format!("library `{prefix}` path must not be empty or contain NUL bytes"));
    }
    if raw.starts_with('/') || raw.contains('\\') {
        return Err(format!(
            "library `{prefix}` path `{raw}` must be a relative path inside the repository snapshot (no leading `/` or backslashes)"
        ));
    }
    if raw.as_bytes().get(1) == Some(&b':') {
        return Err(format!(
            "library `{prefix}` path `{raw}` must be a relative path inside the repository snapshot"
        ));
    }
    let mut parts: Vec<&str> = Vec::new();
    for segment in raw.split('/') {
        match segment {
            "" | "." => continue,
            ".." => {
                return Err(format!(
                    "library `{prefix}` path `{raw}` must stay within the repository snapshot (`..` is not allowed)"
                ));
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return Err(format!(
            "library `{prefix}` path `{raw}` must point to a subdirectory inside the repository snapshot, not the Experience root"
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
) -> Result<(), String> {
    match section {
        Section::Experience => match key {
            "root" => {
                let val = parse_toml_string(raw_val, line_no)?;
                if val.trim().is_empty() {
                    return Err(format!(
                        "`nux.toml` line {line_no}: `experience.root` must not be empty"
                    ));
                }
                cfg.root = Some(val);
            }
            "bundle_id" => {
                let val = parse_toml_string(raw_val, line_no)?;
                if val.trim().is_empty() {
                    return Err(format!(
                        "`nux.toml` line {line_no}: `experience.bundle_id` must not be empty"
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
                            "`nux.toml` line {line_no}: `experience.platform` must be `standalone` or `nuxie`, not `{other}`"
                        ));
                    }
                });
            }
            "profile" => {
                let val = parse_toml_string(raw_val, line_no)?;
                cfg.profile = match val.as_str() {
                    "experience" => CompileProfile::Experience,
                    "app" => CompileProfile::App,
                    other => {
                        return Err(format!(
                            "`nux.toml` line {line_no}: `experience.profile` must be `experience` or `app`, not `{other}`"
                        ));
                    }
                };
            }
            "version" => {
                let v = parse_toml_positive_int(raw_val, line_no)?;
                cfg.version = Some(v);
            }
            other => {
                return Err(format!(
                    "`nux.toml` line {line_no}: unknown key `{other}` in `[experience]`"
                ));
            }
        },
        Section::Libraries => {
            if is_reserved_package_prefix(key) {
                return Err(format!(
                    "`nux.toml` line {line_no}: library prefix `{key}` is reserved"
                ));
            }
            if !is_valid_package_prefix(key) {
                return Err(format!(
                    "`nux.toml` line {line_no}: invalid library prefix `{key}`"
                ));
            }
            let dir = parse_toml_string(raw_val, line_no)?;
            if dir.trim().is_empty() {
                return Err(format!(
                    "`nux.toml` line {line_no}: library `{key}` path must not be empty"
                ));
            }
            cfg.libraries.insert(key.to_owned(), dir);
        }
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
/// respecting quoted strings and nested `{ ... }` tables while rejecting
/// empty/trailing-comma items per TOML 1.0.
fn split_inline_table_entries(inner: &str, line_no: usize) -> Result<Vec<&str>, String> {
    let mut entries = Vec::new();
    let mut start = 0usize;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    let mut brace_depth: usize = 0;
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
                ',' if brace_depth == 0 => {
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
    let tail = inner.get(start..).unwrap_or("").trim();
    if tail.is_empty() {
        return Err(format!(
            "`nux.toml` line {line_no}: trailing comma in inline table"
        ));
    }
    entries.push(tail);
    Ok(entries)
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
    fn parses_complete_nux_toml_including_standard_toml_features() {
        let raw = r#"
# Standalone experience manifest
[experience]
root = "\u0061pp"
bundle_id = "com.acme.onboarding" # comment with "quotes"
platform = "standalone"
version = 1_000

[libraries]
"acme" = "./libs/acme"
revenuecat = './vendor/rc'

[signing]
key_env = "NUX_SIGNING_KEY"
key_id = "acme-prod-2026"
"#;
        let cfg = parse_project_config(raw).expect("valid nux.toml");
        assert_eq!(cfg.root.as_deref(), Some("app"));
        assert_eq!(cfg.bundle_id.as_deref(), Some("com.acme.onboarding"));
        assert_eq!(cfg.platform, Some(TargetPlatform::Standalone));
        assert_eq!(cfg.version, Some(1_000));
        assert_eq!(cfg.libraries.get("acme").map(String::as_str), Some("./libs/acme"));
        assert_eq!(cfg.libraries.get("revenuecat").map(String::as_str), Some("./vendor/rc"));
        assert_eq!(cfg.signing_key_env.as_deref(), Some("NUX_SIGNING_KEY"));
        assert_eq!(cfg.signing_key_id.as_deref(), Some("acme-prod-2026"));

        let dotted = "experience.root = \"\\U00000061pp\"\nexperience.version = +42\n";
        let cfg2 = parse_project_config(dotted).expect("dotted TOML");
        assert_eq!(cfg2.root.as_deref(), Some("app"));
        assert_eq!(cfg2.version, Some(42));

        let inline = "experience = { root = \"main\", platform = \"standalone\", version = 7 }\nsigning = { key_env = \"K\", key_id = \"k1\" }\n";
        let cfg3 = parse_project_config(inline).expect("inline table TOML");
        assert_eq!(cfg3.root.as_deref(), Some("main"));
        assert_eq!(cfg3.platform, Some(TargetPlatform::Standalone));
        assert_eq!(cfg3.version, Some(7));
        assert_eq!(cfg3.signing_key_env.as_deref(), Some("K"));
        assert_eq!(cfg3.signing_key_id.as_deref(), Some("k1"));
    }

    #[test]
    fn rejects_invalid_sections_duplicates_reserved_prefixes_and_raw_keys() {
        assert!(parse_project_config("\u{feff}[experience]\nroot = \"main\"\n").is_err());
        assert!(parse_project_config("[unknown]\nfoo = \"bar\"\n").is_err());
        assert!(parse_project_config("[experience]\nroot = \"a\"\n[experience]\n").is_err());
        assert!(parse_project_config("signing.key_env = \"K\"\n[signing]\nkey_id = \"a\"\n").is_err());
        assert!(parse_project_config("[experience]\nroot = \"a\"\nroot = \"b\"\n").is_err());
        assert!(parse_project_config("[experience]\nversion = 0\n").is_err());
        assert!(parse_project_config("[experience]\nversion = -1\n").is_err());
        assert!(parse_project_config("[experience]\nversion = 01\n").is_err());
        assert!(parse_project_config("[experience]\nversion = 1__0\n").is_err());
        assert!(parse_project_config("[experience]\nversion = 9007199254740992\n").is_err());
        assert!(parse_project_config("[experience]\nroot = \"\\uD800\"\n").is_err());
        assert!(parse_project_config("[libraries]\n\"nux\" = \"./a\"\n").is_err());
        assert!(parse_project_config("[libraries]\n\"nuxie\" = \"./a\"\n").is_err());
        assert!(parse_project_config("[libraries]\n\"..\" = \"./a\"\n").is_err());
        assert!(parse_project_config("[signing]\nkey_env = \"-----BEGIN PRIVATE KEY-----\"\n").is_err());
        assert!(parse_project_config("[signing]\nkey_id = \"bad/id\"\n").is_err());
    }

    #[test]
    fn normalizes_and_confines_snapshot_library_dirs() {
        assert_eq!(normalize_snapshot_library_dir("acme", "./libs/acme/").unwrap(), "libs/acme");
        assert_eq!(normalize_snapshot_library_dir("acme", "vendor/acme").unwrap(), "vendor/acme");
        assert!(normalize_snapshot_library_dir("acme", ".").is_err());
        assert!(normalize_snapshot_library_dir("acme", "./").is_err());
        assert!(normalize_snapshot_library_dir("acme", "/etc/passwd").is_err());
        assert!(normalize_snapshot_library_dir("acme", "../shared").is_err());
        assert!(normalize_snapshot_library_dir("acme", "libs/../escape").is_err());
        assert!(normalize_snapshot_library_dir("acme", r"libs\acme").is_err());
        assert!(normalize_snapshot_library_dir("acme", "C:/libs").is_err());
    }

    #[test]
    fn parses_app_profile_and_typed_modules() {
        let raw = r#"
[experience]
root = "main"
bundle_id = "ai.nuxie.editor"
platform = "standalone"
profile = "app"

[libraries]
"nuxie-kit" = "./libs/nuxie-kit"

[modules]
"nuxie-canvas" = { web = "./modules/web/nuxie-canvas.ts", apple = "NuxieCanvasModule" }
"code-pane" = "./modules/web/code-pane.ts"
"apple-only" = { apple = "AppleHostView" }
"#;
        let cfg = parse_project_config(raw).expect("valid app-profile nux.toml");
        assert_eq!(cfg.profile, CompileProfile::App);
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

        // `[modules]` declared before `[experience]` still parses cleanly when `profile = "app"`.
        let reordered = r#"
[modules]
"nuxie-canvas" = { web = "./canvas.ts" }

[experience]
profile = "app"
"#;
        let cfg2 = parse_project_config(reordered).expect("modules before experience");
        assert_eq!(cfg2.profile, CompileProfile::App);
        assert!(cfg2.modules.contains_key("nuxie-canvas"));

        // Top-level inline `modules = { ... }` with nested inline table also parses.
        let inline = "experience = { profile = \"app\" }\nmodules = { \"nuxie-canvas\" = { web = \"./c.ts\", apple = \"CView\" } }\n";
        let cfg3 = parse_project_config(inline).expect("inline modules table");
        assert_eq!(cfg3.profile, CompileProfile::App);
        assert!(cfg3.modules.contains_key("nuxie-canvas"));

        // Default profile is `experience`.
        let default_cfg = parse_project_config("[experience]\nroot = \"main\"\n").expect("default");
        assert_eq!(default_cfg.profile, CompileProfile::Experience);

        // Explicit `profile = "experience"` is accepted.
        let explicit_exp = parse_project_config("[experience]\nprofile = \"experience\"\n").expect("explicit experience");
        assert_eq!(explicit_exp.profile, CompileProfile::Experience);
    }

    #[test]
    fn rejects_modules_under_experience_and_invalid_profiles_or_module_tags() {
        // `[modules]` refused when profile is omitted or `"experience"`.
        assert!(parse_project_config("[modules]\n\"nuxie-canvas\" = \"./c.ts\"\n").is_err());
        assert!(parse_project_config("[experience]\nprofile = \"experience\"\n[modules]\n\"nuxie-canvas\" = \"./c.ts\"\n").is_err());
        assert!(parse_project_config("[experience]\nprofile = \"experience\"\n[modules]\n").is_err());
        assert!(parse_project_config("modules = {}\n").is_err());

        // Unknown profile refused.
        assert!(parse_project_config("[experience]\nprofile = \"desktop\"\n").is_err());

        // `profile = "app"` cannot combine with `platform = "nuxie"`.
        assert!(parse_project_config("[experience]\nprofile = \"app\"\nplatform = \"nuxie\"\n").is_err());

        // Invalid module tag names refused (no hyphen, uppercase, leading digit, trailing hyphen, double hyphen).
        for bad_tag in ["canvas", "Nuxie-Canvas", "1-canvas", "nuxie-", "nuxie--canvas", "-canvas"] {
            let raw = format!("[experience]\nprofile = \"app\"\n[modules]\n\"{bad_tag}\" = \"./c.ts\"\n");
            assert!(parse_project_config(&raw).is_err(), "expected tag `{bad_tag}` to be rejected");
        }

        // Reserved shipped library tags refused.
        for reserved in ["shader-effect", "shader-paint", "text-motion", "recording-device", "target-device"] {
            let raw = format!("[experience]\nprofile = \"app\"\n[modules]\n\"{reserved}\" = \"./c.ts\"\n");
            assert!(parse_project_config(&raw).is_err(), "expected reserved tag `{reserved}` to be rejected");
        }

        // Invalid module configs refused (empty table, unknown target, duplicate target, empty path).
        assert!(parse_project_config("[experience]\nprofile = \"app\"\n[modules]\n\"nuxie-canvas\" = {}\n").is_err());
        assert!(parse_project_config("[experience]\nprofile = \"app\"\n[modules]\n\"nuxie-canvas\" = { android = \"X\" }\n").is_err());
        assert!(parse_project_config("[experience]\nprofile = \"app\"\n[modules]\n\"nuxie-canvas\" = { web = \"a\", web = \"b\" }\n").is_err());
        assert!(parse_project_config("[experience]\nprofile = \"app\"\n[modules]\n\"nuxie-canvas\" = \"\"\n").is_err());
        assert!(parse_project_config("[experience]\nprofile = \"app\"\n[modules]\n\"nuxie-canvas\" = { web = \"  \" }\n").is_err());
    }
}
