use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CoreRegistrySourceMetadata {
    pub core_registry_relative_path: String,
    pub core_registry_sha256: String,
    pub generated_headers_sha256: String,
    pub generated_header_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TypeKeyEntry {
    pub symbol: String,
    pub key: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PropertyKeyEntry {
    pub symbol: String,
    pub key: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FieldTypeIdEntry {
    pub symbol: String,
    pub id: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PropertyFieldTypeEntry {
    pub property_symbol: String,
    pub property_key: u16,
    pub field_type_symbol: String,
    pub field_type_id: i32,
    pub header_compatible: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TypeAllowedPropertyEntry {
    pub type_symbol: String,
    pub type_key: u16,
    pub property_keys: Vec<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CoreRegistryMetadata {
    pub source: CoreRegistrySourceMetadata,
    pub type_keys: Vec<TypeKeyEntry>,
    pub property_keys: Vec<PropertyKeyEntry>,
    pub field_type_ids: Vec<FieldTypeIdEntry>,
    pub property_field_types: Vec<PropertyFieldTypeEntry>,
    pub type_allowed_properties: Vec<TypeAllowedPropertyEntry>,
}

#[derive(Debug, Error)]
pub enum MetadataExtractError {
    #[error("missing core registry header: {path}")]
    MissingCoreRegistryHeader { path: String },
    #[error("missing generated header directory: {path}")]
    MissingGeneratedHeadersDir { path: String },
    #[error("missing field-types header directory: {path}")]
    MissingFieldTypesDir { path: String },
    #[error("failed to read file: {path}: {source}")]
    ReadFile {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to traverse directory tree from {root_path} (at {error_path}): {source}")]
    WalkDir {
        root_path: String,
        error_path: String,
        #[source]
        source: walkdir::Error,
    },
    #[error("failed to parse integer from token '{token}'")]
    ParseInt { token: String },
    #[error("failed to resolve type keys for symbols: {symbols:?}")]
    UnresolvedTypeKeys { symbols: Vec<String> },
    #[error("failed to resolve property keys for symbols: {symbols:?}")]
    UnresolvedPropertyKeys { symbols: Vec<String> },
    #[error("failed to resolve field type ids for symbols: {symbols:?}")]
    UnresolvedFieldTypeIds { symbols: Vec<String> },
    #[error("missing propertyFieldId block in core_registry.hpp")]
    MissingPropertyFieldIdBlock,
}

pub fn extract_core_registry_metadata(
    rive_runtime_root: impl AsRef<Path>,
) -> Result<CoreRegistryMetadata, MetadataExtractError> {
    let runtime_root = rive_runtime_root.as_ref();
    let core_registry_path = runtime_root.join("include/rive/generated/core_registry.hpp");
    let generated_headers_dir = runtime_root.join("include/rive/generated");
    let field_types_dir = runtime_root.join("include/rive/core/field_types");

    if !core_registry_path.exists() {
        return Err(MetadataExtractError::MissingCoreRegistryHeader {
            path: core_registry_path.display().to_string(),
        });
    }
    if !generated_headers_dir.is_dir() {
        return Err(MetadataExtractError::MissingGeneratedHeadersDir {
            path: generated_headers_dir.display().to_string(),
        });
    }
    if !field_types_dir.is_dir() {
        return Err(MetadataExtractError::MissingFieldTypesDir {
            path: field_types_dir.display().to_string(),
        });
    }

    let core_registry = read_to_string(&core_registry_path)?;
    let core_registry_sha256 = sha256_hex(core_registry.as_bytes());

    let generated_header_paths = collect_files_with_suffix(&generated_headers_dir, "_base.hpp")?;
    let generated_headers_sha256 =
        hash_files_with_relative_paths(&generated_headers_dir, &generated_header_paths)?;

    let field_type_paths = collect_files_with_suffix(&field_types_dir, "_type.hpp")?;
    let field_type_ids_by_symbol = parse_field_type_ids(&field_type_paths)?;

    let parsed_generated_headers = parse_generated_headers(&generated_header_paths)?;
    let type_keys_by_symbol = parsed_generated_headers.type_keys_by_symbol;
    let property_keys_by_symbol = parsed_generated_headers.property_keys_by_symbol;
    let type_is_typeof_symbols = parsed_generated_headers.type_is_typeof_symbols;

    let make_core_type_symbols = parse_make_core_instance_types(&core_registry);
    let mut property_field_types_by_symbol = parse_property_field_types(&core_registry)?;
    for property_symbol in parse_bool_setter_property_symbols(&core_registry)? {
        property_field_types_by_symbol
            .entry(property_symbol)
            .or_insert_with(|| "CoreBoolType".to_string());
    }

    let mut unresolved_type_symbols = Vec::new();
    let mut type_keys = Vec::new();
    for symbol in make_core_type_symbols {
        match type_keys_by_symbol.get(&symbol) {
            Some(key) => type_keys.push(TypeKeyEntry { symbol, key: *key }),
            None => unresolved_type_symbols.push(symbol),
        }
    }
    if !unresolved_type_symbols.is_empty() {
        unresolved_type_symbols.sort();
        return Err(MetadataExtractError::UnresolvedTypeKeys {
            symbols: unresolved_type_symbols,
        });
    }
    type_keys.sort_by(|left, right| {
        left.key
            .cmp(&right.key)
            .then_with(|| left.symbol.cmp(&right.symbol))
    });

    let mut property_keys: Vec<PropertyKeyEntry> = property_keys_by_symbol
        .iter()
        .map(|(symbol, key)| PropertyKeyEntry {
            symbol: symbol.clone(),
            key: *key,
        })
        .collect();
    property_keys.sort_by(|left, right| {
        left.key
            .cmp(&right.key)
            .then_with(|| left.symbol.cmp(&right.symbol))
    });

    let mut field_type_ids: Vec<FieldTypeIdEntry> = field_type_ids_by_symbol
        .iter()
        .map(|(symbol, id)| FieldTypeIdEntry {
            symbol: symbol.clone(),
            id: *id,
        })
        .collect();
    field_type_ids.sort_by(|left, right| {
        left.id
            .cmp(&right.id)
            .then_with(|| left.symbol.cmp(&right.symbol))
    });

    let mut unresolved_property_symbols = Vec::new();
    let mut unresolved_field_type_symbols = Vec::new();
    let mut property_field_types = Vec::new();

    for (property_symbol, field_type_symbol) in property_field_types_by_symbol {
        let Some(property_key) = property_keys_by_symbol.get(&property_symbol).copied() else {
            unresolved_property_symbols.push(property_symbol);
            continue;
        };

        let Some(field_type_id) = field_type_ids_by_symbol.get(&field_type_symbol).copied() else {
            unresolved_field_type_symbols.push(field_type_symbol);
            continue;
        };

        let header_compatible = matches!(
            field_type_symbol.as_str(),
            "CoreUintType" | "CoreStringType" | "CoreDoubleType" | "CoreColorType"
        );

        property_field_types.push(PropertyFieldTypeEntry {
            property_symbol,
            property_key,
            field_type_symbol,
            field_type_id,
            header_compatible,
        });
    }

    if !unresolved_property_symbols.is_empty() {
        unresolved_property_symbols.sort();
        unresolved_property_symbols.dedup();
        return Err(MetadataExtractError::UnresolvedPropertyKeys {
            symbols: unresolved_property_symbols,
        });
    }

    if !unresolved_field_type_symbols.is_empty() {
        unresolved_field_type_symbols.sort();
        unresolved_field_type_symbols.dedup();
        return Err(MetadataExtractError::UnresolvedFieldTypeIds {
            symbols: unresolved_field_type_symbols,
        });
    }

    property_field_types.sort_by(|left, right| {
        left.property_key
            .cmp(&right.property_key)
            .then_with(|| left.property_symbol.cmp(&right.property_symbol))
    });

    let mut type_allowed_properties = Vec::new();
    for type_entry in &type_keys {
        let mut assignable_symbols = type_is_typeof_symbols
            .get(&type_entry.symbol)
            .cloned()
            .unwrap_or_default();
        assignable_symbols.insert(type_entry.symbol.clone());

        let mut property_keys_for_type: Vec<u16> = property_keys_by_symbol
            .iter()
            .filter_map(|(property_symbol, property_key)| {
                let owner_symbol = property_symbol.split_once("::")?.0;
                if assignable_symbols.contains(owner_symbol) {
                    Some(*property_key)
                } else {
                    None
                }
            })
            .collect();

        property_keys_for_type.sort();
        property_keys_for_type.dedup();

        type_allowed_properties.push(TypeAllowedPropertyEntry {
            type_symbol: type_entry.symbol.clone(),
            type_key: type_entry.key,
            property_keys: property_keys_for_type,
        });
    }

    let metadata = CoreRegistryMetadata {
        source: CoreRegistrySourceMetadata {
            core_registry_relative_path: "include/rive/generated/core_registry.hpp".to_string(),
            core_registry_sha256,
            generated_headers_sha256,
            generated_header_count: generated_header_paths.len(),
        },
        type_keys,
        property_keys,
        field_type_ids,
        property_field_types,
        type_allowed_properties,
    };

    Ok(metadata)
}

pub fn render_rust_metadata_module(metadata: &CoreRegistryMetadata) -> String {
    let mut out = String::new();

    out.push_str("// Generated by rive-compiler-cli extract-metadata.\n");
    out.push_str("// Do not edit manually.\n\n");

    out.push_str("pub const CORE_REGISTRY_SHA256: &str = \"");
    out.push_str(&metadata.source.core_registry_sha256);
    out.push_str("\";\n");

    out.push_str("pub const GENERATED_HEADERS_SHA256: &str = \"");
    out.push_str(&metadata.source.generated_headers_sha256);
    out.push_str("\";\n\n");

    out.push_str("pub const TYPE_KEYS: &[(&str, u16)] = &[\n");
    for entry in &metadata.type_keys {
        out.push_str("    (\"");
        out.push_str(&entry.symbol);
        out.push_str("\", ");
        out.push_str(&entry.key.to_string());
        out.push_str("),\n");
    }
    out.push_str("];\n\n");

    out.push_str("pub const PROPERTY_KEYS: &[(&str, u16)] = &[\n");
    for entry in &metadata.property_keys {
        out.push_str("    (\"");
        out.push_str(&entry.symbol);
        out.push_str("\", ");
        out.push_str(&entry.key.to_string());
        out.push_str("),\n");
    }
    out.push_str("];\n\n");

    out.push_str("pub const FIELD_TYPE_IDS: &[(&str, i32)] = &[\n");
    for entry in &metadata.field_type_ids {
        out.push_str("    (\"");
        out.push_str(&entry.symbol);
        out.push_str("\", ");
        out.push_str(&entry.id.to_string());
        out.push_str("),\n");
    }
    out.push_str("];\n\n");

    out.push_str("pub const PROPERTY_FIELD_TYPES: &[(&str, u16, &str, i32, bool)] = &[\n");
    for entry in &metadata.property_field_types {
        out.push_str("    (\"");
        out.push_str(&entry.property_symbol);
        out.push_str("\", ");
        out.push_str(&entry.property_key.to_string());
        out.push_str(", \"");
        out.push_str(&entry.field_type_symbol);
        out.push_str("\", ");
        out.push_str(&entry.field_type_id.to_string());
        out.push_str(", ");
        out.push_str(if entry.header_compatible {
            "true"
        } else {
            "false"
        });
        out.push_str("),\n");
    }
    out.push_str("];\n");

    out.push_str("\n");
    out.push_str("pub const TYPE_ALLOWED_PROPERTY_KEYS: &[(u16, u16)] = &[\n");
    for entry in &metadata.type_allowed_properties {
        for property_key in &entry.property_keys {
            out.push_str("    (");
            out.push_str(&entry.type_key.to_string());
            out.push_str(", ");
            out.push_str(&property_key.to_string());
            out.push_str("),\n");
        }
    }
    out.push_str("];\n");

    out
}

fn read_to_string(path: &Path) -> Result<String, MetadataExtractError> {
    fs::read_to_string(path).map_err(|source| MetadataExtractError::ReadFile {
        path: path.display().to_string(),
        source,
    })
}

fn read_to_bytes(path: &Path) -> Result<Vec<u8>, MetadataExtractError> {
    fs::read(path).map_err(|source| MetadataExtractError::ReadFile {
        path: path.display().to_string(),
        source,
    })
}

fn collect_files_with_suffix(
    root: &Path,
    suffix: &str,
) -> Result<Vec<PathBuf>, MetadataExtractError> {
    let mut paths = Vec::new();

    for entry in WalkDir::new(root) {
        let entry = entry.map_err(|source| MetadataExtractError::WalkDir {
            root_path: root.display().to_string(),
            error_path: source
                .path()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| root.display().to_string()),
            source,
        })?;
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|value| value.to_str()) {
            if name.ends_with(suffix) {
                paths.push(path.to_path_buf());
            }
        }
    }

    paths.sort();
    Ok(paths)
}

fn hash_files_with_relative_paths(
    root: &Path,
    paths: &[PathBuf],
) -> Result<String, MetadataExtractError> {
    let mut hasher = Sha256::new();
    for path in paths {
        let relative_path = path.strip_prefix(root).unwrap_or(path.as_path());
        hasher.update(relative_path.to_string_lossy().as_bytes());
        let bytes = read_to_bytes(path)?;
        hasher.update(&bytes);
    }
    Ok(hex_encode(&hasher.finalize()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_encode(&hasher.finalize())
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

struct ParsedGeneratedHeaders {
    type_keys_by_symbol: BTreeMap<String, u16>,
    property_keys_by_symbol: BTreeMap<String, u16>,
    type_is_typeof_symbols: BTreeMap<String, BTreeSet<String>>,
}

fn parse_generated_headers(
    header_paths: &[PathBuf],
) -> Result<ParsedGeneratedHeaders, MetadataExtractError> {
    let class_regex = Regex::new(r"class\s+([A-Za-z0-9_]+Base)\s*:").expect("valid regex");
    let type_key_regex =
        Regex::new(r"static const uint16_t typeKey\s*=\s*(\d+)").expect("valid regex");
    let property_key_regex =
        Regex::new(r"static const uint16_t\s+([A-Za-z0-9_]+PropertyKey)\s*=\s*(\d+)")
            .expect("valid regex");
    let is_type_of_case_regex =
        Regex::new(r"case\s+([A-Za-z0-9_]+Base)::typeKey\s*:").expect("valid regex");

    let mut type_keys_by_symbol = BTreeMap::new();
    let mut property_keys_by_symbol = BTreeMap::new();
    let mut type_is_typeof_symbols: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for header_path in header_paths {
        let content = read_to_string(header_path)?;

        let class_symbol = class_regex
            .captures(&content)
            .and_then(|caps| caps.get(1))
            .map(|value| value.as_str().to_string());

        if let Some(class_symbol) = class_symbol {
            let is_type_of_symbols: BTreeSet<String> = is_type_of_case_regex
                .captures_iter(&content)
                .filter_map(|caps| caps.get(1).map(|value| value.as_str().to_string()))
                .collect();
            if !is_type_of_symbols.is_empty() {
                type_is_typeof_symbols.insert(class_symbol.clone(), is_type_of_symbols);
            }

            if let Some(caps) = type_key_regex.captures(&content) {
                let token = caps
                    .get(1)
                    .map(|value| value.as_str())
                    .unwrap_or_default()
                    .to_string();
                let key = token
                    .parse::<u16>()
                    .map_err(|_| MetadataExtractError::ParseInt {
                        token: token.clone(),
                    })?;
                type_keys_by_symbol.insert(class_symbol.clone(), key);
            }

            for caps in property_key_regex.captures_iter(&content) {
                let property_name = caps
                    .get(1)
                    .map(|value| value.as_str())
                    .unwrap_or_default()
                    .to_string();
                let key_token = caps
                    .get(2)
                    .map(|value| value.as_str())
                    .unwrap_or_default()
                    .to_string();
                let key = key_token
                    .parse::<u16>()
                    .map_err(|_| MetadataExtractError::ParseInt {
                        token: key_token.clone(),
                    })?;
                property_keys_by_symbol.insert(format!("{}::{}", class_symbol, property_name), key);
            }
        }
    }

    Ok(ParsedGeneratedHeaders {
        type_keys_by_symbol,
        property_keys_by_symbol,
        type_is_typeof_symbols,
    })
}

fn parse_field_type_ids(
    field_type_paths: &[PathBuf],
) -> Result<BTreeMap<String, i32>, MetadataExtractError> {
    let class_regex = Regex::new(r"class\s+(Core[A-Za-z0-9_]+Type)").expect("valid regex");
    let id_regex = Regex::new(r"static const int id\s*=\s*(-?\d+)").expect("valid regex");

    let mut field_type_ids = BTreeMap::new();

    for path in field_type_paths {
        let content = read_to_string(path)?;
        let Some(class_symbol) = class_regex
            .captures(&content)
            .and_then(|caps| caps.get(1))
            .map(|value| value.as_str().to_string())
        else {
            continue;
        };

        let Some(id_token) = id_regex
            .captures(&content)
            .and_then(|caps| caps.get(1))
            .map(|value| value.as_str().to_string())
        else {
            continue;
        };

        let id = id_token
            .parse::<i32>()
            .map_err(|_| MetadataExtractError::ParseInt {
                token: id_token.clone(),
            })?;
        field_type_ids.insert(class_symbol, id);
    }

    Ok(field_type_ids)
}

fn parse_make_core_instance_types(core_registry: &str) -> BTreeSet<String> {
    let regex = Regex::new(r"case\s+([A-Za-z0-9_]+Base)::typeKey\s*:").expect("valid regex");
    regex
        .captures_iter(core_registry)
        .filter_map(|caps| caps.get(1).map(|value| value.as_str().to_string()))
        .collect()
}

fn parse_property_field_types(
    core_registry: &str,
) -> Result<BTreeMap<String, String>, MetadataExtractError> {
    let start = core_registry
        .find("static int propertyFieldId(int propertyKey)")
        .ok_or(MetadataExtractError::MissingPropertyFieldIdBlock)?;

    let from_start = &core_registry[start..];
    let end_relative = from_start
        .find("static bool isCallback")
        .ok_or(MetadataExtractError::MissingPropertyFieldIdBlock)?;

    let block = &from_start[..end_relative];
    let normalized_block = Regex::new(r"::\s*\n\s*")
        .expect("valid regex")
        .replace_all(block, "::");
    let grouped_cases_regex = Regex::new(
        r"(?s)(?P<cases>(?:\s*case\s+[A-Za-z0-9_]+Base::[A-Za-z0-9_]+PropertyKey\s*:\s*)+)\s*return\s+(?P<field>[A-Za-z0-9_]+)::id\s*;",
    )
    .expect("valid regex");
    let case_symbol_regex = Regex::new(r"case\s+([A-Za-z0-9_]+Base::[A-Za-z0-9_]+PropertyKey)\s*:")
        .expect("valid regex");

    let mut property_field_types = BTreeMap::new();

    for caps in grouped_cases_regex.captures_iter(&normalized_block) {
        let cases_block = caps
            .name("cases")
            .map(|value| value.as_str())
            .unwrap_or_default();
        let field_type_symbol = caps
            .name("field")
            .map(|value| value.as_str().to_string())
            .unwrap_or_default();

        for case_caps in case_symbol_regex.captures_iter(cases_block) {
            if let Some(property_symbol) = case_caps.get(1).map(|value| value.as_str().to_string())
            {
                property_field_types.insert(property_symbol, field_type_symbol.clone());
            }
        }
    }

    Ok(property_field_types)
}

fn parse_bool_setter_property_symbols(
    core_registry: &str,
) -> Result<BTreeSet<String>, MetadataExtractError> {
    let start = core_registry
        .find("static void setBool(Core* object, int propertyKey, bool value)")
        .ok_or(MetadataExtractError::MissingPropertyFieldIdBlock)?;

    let from_start = &core_registry[start..];
    let end_relative = ["static void setCallback", "static uint32_t getUint"]
        .iter()
        .filter_map(|marker| from_start.find(marker))
        .min()
        .ok_or(MetadataExtractError::MissingPropertyFieldIdBlock)?;

    let block = &from_start[..end_relative];
    let normalized_block = Regex::new(r"::\s*\n\s*")
        .expect("valid regex")
        .replace_all(block, "::");
    let case_symbol_regex = Regex::new(r"case\s+([A-Za-z0-9_]+Base::[A-Za-z0-9_]+PropertyKey)\s*:")
        .expect("valid regex");

    Ok(case_symbol_regex
        .captures_iter(&normalized_block)
        .filter_map(|caps| caps.get(1).map(|value| value.as_str().to_string()))
        .collect())
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn parse_property_field_types_handles_multiline_case_symbols() {
        let input = r#"
            static int propertyFieldId(int propertyKey)
            {
                switch (propertyKey)
                {
                    case ViewModelPropertyViewModelBase::
                        viewModelReferenceIdPropertyKey:
                    case ComponentBase::parentIdPropertyKey:
                        return CoreUintType::id;
                    case ComponentBase::namePropertyKey:
                        return CoreStringType::id;
                    default:
                        return -1;
                }
            }
            static bool isCallback(uint32_t propertyKey)
            {
            }
        "#;

        let parsed = parse_property_field_types(input).expect("should parse");

        assert_eq!(
            parsed
                .get("ViewModelPropertyViewModelBase::viewModelReferenceIdPropertyKey")
                .map(String::as_str),
            Some("CoreUintType")
        );
        assert_eq!(
            parsed
                .get("ComponentBase::parentIdPropertyKey")
                .map(String::as_str),
            Some("CoreUintType")
        );
        assert_eq!(
            parsed
                .get("ComponentBase::namePropertyKey")
                .map(String::as_str),
            Some("CoreStringType")
        );
    }

    #[test]
    fn parse_bool_setter_property_symbols_handles_synthetic_bool_properties() {
        let input = r#"
            static void setBool(Core* object, int propertyKey, bool value)
            {
                switch (propertyKey)
                {
                    case LayoutComponentBase::clipPropertyKey:
                        object->as<LayoutComponentBase>()->clip(value);
                        break;
                    case SemanticDataBase::
                        isExpandedPropertyKey:
                    {
                        auto* _o = object->as<SemanticDataBase>();
                        if (_o)
                        {
                            _o->stateFlags(value ? 1 : 0);
                        }
                        break;
                    }
                }
            }
            static void setCallback(Core* object, int propertyKey, CallbackData value)
            {
                switch (propertyKey)
                {
                    case EventBase::triggerPropertyKey:
                        object->as<EventBase>()->trigger(value);
                        break;
                }
            }
            static uint32_t getUint(Core* object, int propertyKey)
            {
                return 0;
            }
        "#;

        let parsed = parse_bool_setter_property_symbols(input).expect("should parse");

        assert!(parsed.contains("LayoutComponentBase::clipPropertyKey"));
        assert!(parsed.contains("SemanticDataBase::isExpandedPropertyKey"));
        assert!(!parsed.contains("EventBase::triggerPropertyKey"));
    }

    #[test]
    fn render_rust_metadata_module_includes_core_sections() {
        let metadata = CoreRegistryMetadata {
            source: CoreRegistrySourceMetadata {
                core_registry_relative_path: "include/rive/generated/core_registry.hpp".to_string(),
                core_registry_sha256: "abc123".to_string(),
                generated_headers_sha256: "def456".to_string(),
                generated_header_count: 2,
            },
            type_keys: vec![TypeKeyEntry {
                symbol: "ComponentBase".to_string(),
                key: 10,
            }],
            property_keys: vec![PropertyKeyEntry {
                symbol: "ComponentBase::namePropertyKey".to_string(),
                key: 4,
            }],
            field_type_ids: vec![FieldTypeIdEntry {
                symbol: "CoreStringType".to_string(),
                id: 1,
            }],
            property_field_types: vec![PropertyFieldTypeEntry {
                property_symbol: "ComponentBase::namePropertyKey".to_string(),
                property_key: 4,
                field_type_symbol: "CoreStringType".to_string(),
                field_type_id: 1,
                header_compatible: true,
            }],
            type_allowed_properties: vec![TypeAllowedPropertyEntry {
                type_symbol: "ComponentBase".to_string(),
                type_key: 10,
                property_keys: vec![4],
            }],
        };

        let module = render_rust_metadata_module(&metadata);

        assert!(module.contains("pub const CORE_REGISTRY_SHA256"));
        assert!(module.contains("pub const TYPE_KEYS"));
        assert!(module.contains("pub const PROPERTY_KEYS"));
        assert!(module.contains("pub const FIELD_TYPE_IDS"));
        assert!(module.contains("ComponentBase"));
        assert!(module.contains("ComponentBase::namePropertyKey"));
        assert!(module.contains("CoreStringType"));
        assert!(module.contains("PROPERTY_FIELD_TYPES"));
        assert!(module.contains("TYPE_ALLOWED_PROPERTY_KEYS"));
    }

    #[test]
    fn collect_files_with_suffix_propagates_walkdir_errors() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock should be after unix epoch")
            .as_nanos();
        let missing_root = std::env::temp_dir().join(format!("missing-rive-metadata-{nonce}"));

        let err = collect_files_with_suffix(&missing_root, "_base.hpp")
            .expect_err("missing root should surface walkdir error");

        match err {
            MetadataExtractError::WalkDir {
                root_path,
                error_path,
                ..
            } => {
                assert!(root_path.contains("missing-rive-metadata-"));
                assert!(error_path.contains("missing-rive-metadata-"));
            }
            other => panic!("expected walkdir error, got {other:?}"),
        }
    }
}
