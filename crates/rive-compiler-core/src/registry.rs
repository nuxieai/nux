use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::{DecodeFieldType, HeaderFieldType, RuntimeObjectRecord, RuntimePropertyValue};

#[allow(dead_code)]
mod generated {
    include!("generated/core_registry_keys.rs");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoreFieldType {
    Uint,
    String,
    Double,
    Color,
    Bool,
    Bytes,
}

impl CoreFieldType {
    fn from_symbol(symbol: &str) -> Option<Self> {
        match symbol {
            "CoreUintType" => Some(Self::Uint),
            "CoreStringType" => Some(Self::String),
            "CoreDoubleType" => Some(Self::Double),
            "CoreColorType" => Some(Self::Color),
            "CoreBoolType" => Some(Self::Bool),
            "CoreBytesType" => Some(Self::Bytes),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Uint => "uint",
            Self::String => "string",
            Self::Double => "double",
            Self::Color => "color",
            Self::Bool => "bool",
            Self::Bytes => "bytes",
        }
    }

    pub fn to_decode_field_type(self) -> DecodeFieldType {
        match self {
            Self::Uint => DecodeFieldType::Uint,
            Self::String => DecodeFieldType::String,
            Self::Double => DecodeFieldType::Double,
            Self::Color => DecodeFieldType::Color,
            Self::Bool => DecodeFieldType::Bool,
            Self::Bytes => DecodeFieldType::Bytes,
        }
    }

    fn to_header_field_type(self) -> Option<HeaderFieldType> {
        match self {
            Self::Uint => Some(HeaderFieldType::Uint),
            Self::String => Some(HeaderFieldType::String),
            Self::Double => Some(HeaderFieldType::Double),
            Self::Color => Some(HeaderFieldType::Color),
            Self::Bool | Self::Bytes => None,
        }
    }

    pub fn from_runtime_property_value(value: &RuntimePropertyValue) -> Self {
        match value {
            RuntimePropertyValue::Uint(_) => Self::Uint,
            RuntimePropertyValue::String(_) => Self::String,
            RuntimePropertyValue::Double(_) => Self::Double,
            RuntimePropertyValue::Color(_) => Self::Color,
            RuntimePropertyValue::Bool(_) => Self::Bool,
            RuntimePropertyValue::Bytes(_) => Self::Bytes,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PropertyFieldTypeMetadata {
    pub field_type: CoreFieldType,
    pub header_compatible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryTypeEntry {
    pub key: u16,
    pub symbol: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryPropertyEntry {
    pub key: u16,
    pub symbol: String,
    pub field_type: Option<CoreFieldType>,
    pub header_compatible: bool,
}

#[derive(Debug, Clone)]
struct RegistryTables {
    type_keys: BTreeSet<u16>,
    property_keys: BTreeSet<u16>,
    type_symbols_by_key: BTreeMap<u16, String>,
    property_symbols_by_key: BTreeMap<u16, String>,
    property_field_types: BTreeMap<u16, PropertyFieldTypeMetadata>,
    type_allowed_property_keys: BTreeMap<u16, BTreeSet<u16>>,
    /// Fork-band properties the runtime adds to upstream types (60023,
    /// StateTransition's `isHold`). An upstream reader does not know them.
    augmentation_keys: BTreeSet<u16>,
}

fn registry_tables() -> &'static RegistryTables {
    static TABLES: OnceLock<RegistryTables> = OnceLock::new();
    TABLES.get_or_init(build_registry_tables)
}

fn build_registry_tables() -> RegistryTables {
    let mut type_symbols_by_key: BTreeMap<u16, String> = generated::TYPE_KEYS
        .iter()
        .map(|(symbol, key)| (*key, (*symbol).to_string()))
        .collect();

    let mut property_symbols_by_key: BTreeMap<u16, String> = generated::PROPERTY_KEYS
        .iter()
        .map(|(symbol, key)| (*key, (*symbol).to_string()))
        .collect();

    let mut property_field_types = BTreeMap::new();
    for (_, property_key, field_type_symbol, _, header_compatible) in
        generated::PROPERTY_FIELD_TYPES
    {
        let Some(field_type) = CoreFieldType::from_symbol(field_type_symbol) else {
            continue;
        };

        property_field_types
            .entry(*property_key)
            .or_insert(PropertyFieldTypeMetadata {
                field_type,
                header_compatible: *header_compatible,
            });
    }

    let mut type_allowed_property_keys: BTreeMap<u16, BTreeSet<u16>> = BTreeMap::new();
    for (type_key, property_key) in generated::TYPE_ALLOWED_PROPERTY_KEYS {
        type_allowed_property_keys
            .entry(*type_key)
            .or_default()
            .insert(*property_key);
    }

    // Read the ported Text, TextInput, BitmapCache, ComponentOrigin, ViewModel, Stroke and
    // LayoutParticipant schema and Nuxie's reserved extension range directly. The historical C++
    // metadata predates text word breaking, native input alignment and obscuring, cache-as-bitmap,
    // global view models, a stroke's position (an inside stroke paints a CSS box's border) and
    // layout participants (an image sized by its CSS); publication must match the runtime that
    // reads these files.
    let ported = |type_key: u16| {
        matches!(type_key, 24 | 125 | 134 | 487 | 653 | 1066)
            || matches!(type_key, 136 | 435 | 569 | 1039)
            || type_key >= 60000
    };
    for definition in nux_schema::generated::DEFINITIONS
        .iter()
        .filter(|definition| ported(definition.type_key.int))
    {
        let type_key = definition.type_key.int;
        if type_key >= 60000 {
            assert!(
                !type_symbols_by_key.contains_key(&type_key),
                "upstream type collides with Nuxie extension {type_key}"
            );
        }
        type_symbols_by_key.insert(type_key, format!("{}Base", definition.name));
        for property in definition.properties {
            // A bitmask passthrough (BitmapCache's cacheEnabled/dither) is a
            // setter over a stored field, never a serialized property: the
            // runtime does not deserialize it, and a file carrying it would
            // leave the reader misaligned. Publication writes the mask.
            if property.bitmask_passthrough.is_some() {
                continue;
            }
            let key = property.key.int;
            if type_key >= 60000 {
                assert!(key >= 60000, "Nuxie extension property is outside reserved range");
                assert!(
                    !property_symbols_by_key.contains_key(&key),
                    "upstream property collides with Nuxie extension {key}"
                );
            }
            property_symbols_by_key.insert(
                key,
                format!("{}Base::{}PropertyKey", definition.name, property.name),
            );
            let field_type = match property.runtime_type {
                nux_schema::FieldKind::Uint => CoreFieldType::Uint,
                nux_schema::FieldKind::String => CoreFieldType::String,
                nux_schema::FieldKind::Double => CoreFieldType::Double,
                nux_schema::FieldKind::Color => CoreFieldType::Color,
                nux_schema::FieldKind::Bool => CoreFieldType::Bool,
                nux_schema::FieldKind::Bytes => CoreFieldType::Bytes,
                nux_schema::FieldKind::Callback => continue,
                nux_schema::FieldKind::Int => {
                    panic!("signed Nuxie extension property needs explicit wire support")
                }
            };
            property_field_types.insert(
                key,
                PropertyFieldTypeMetadata {
                    field_type,
                    header_compatible: field_type.to_header_field_type().is_some(),
                },
            );
        }
        let allowed = property_symbols_by_key
            .keys()
            .copied()
            .filter(|key| nux_schema::object_supports_property(type_key, *key))
            .collect();
        type_allowed_property_keys.insert(type_key, allowed);
    }
    // Augmentations: fork-band properties the runtime adds to an upstream
    // type it does not port whole (StateTransition's `isHold`, 60023). The
    // upstream type keeps the allowed set upstream's C++ metadata gave it;
    // the augmentation joins that set on the type and on every type that
    // inherits it, so nothing upstream already allows changes.
    let mut augmentation_keys = BTreeSet::new();
    for definition in nux_schema::generated::DEFINITIONS
        .iter()
        .filter(|definition| !ported(definition.type_key.int))
    {
        for property in definition.properties {
            let key = property.key.int;
            if key < 60000 || property.bitmask_passthrough.is_some() {
                continue;
            }
            let symbol = format!("{}Base::{}PropertyKey", definition.name, property.name);
            if let Some(conflict) = augmentation_conflict(
                key,
                &symbol,
                generated::PROPERTY_KEYS,
                &property_symbols_by_key,
            ) {
                panic!("{conflict}");
            }
            let field_type = match property.runtime_type {
                nux_schema::FieldKind::Uint => CoreFieldType::Uint,
                nux_schema::FieldKind::String => CoreFieldType::String,
                nux_schema::FieldKind::Double => CoreFieldType::Double,
                nux_schema::FieldKind::Color => CoreFieldType::Color,
                nux_schema::FieldKind::Bool => CoreFieldType::Bool,
                nux_schema::FieldKind::Bytes => CoreFieldType::Bytes,
                nux_schema::FieldKind::Callback => continue,
                nux_schema::FieldKind::Int => {
                    panic!("signed augmentation property needs explicit wire support")
                }
            };
            property_symbols_by_key.insert(key, symbol);
            property_field_types.insert(
                key,
                PropertyFieldTypeMetadata {
                    field_type,
                    header_compatible: field_type.to_header_field_type().is_some(),
                },
            );
            for (type_key, allowed) in type_allowed_property_keys.iter_mut() {
                if nux_schema::object_supports_property(*type_key, key) {
                    allowed.insert(key);
                }
            }
            augmentation_keys.insert(key);
        }
    }
    // Publish live-move records even when the importing runtime predates them.
    use nuxie_scene_compiler::page_composition::live_move_records::*;
    for (kind, name, properties) in [
        (
            LIVE_STEP,
            "LiveStep",
            vec![
                (STEP_NAME, "name", CoreFieldType::String),
                (FROM_ARTBOARD, "fromArtboard", CoreFieldType::String),
                (TO_ARTBOARD, "toArtboard", CoreFieldType::String),
                (
                    FLIGHT_ANIMATION_ID,
                    "flightAnimationId",
                    CoreFieldType::Uint,
                ),
            ],
        ),
        (
            LIVE_STEP_UNIT,
            "LiveStepUnit",
            vec![
                (INCOMING_UNIT_KEY, "incomingUnitKey", CoreFieldType::Uint),
                (OUTGOING_UNIT_KEY, "outgoingUnitKey", CoreFieldType::Uint),
                (
                    INCOMING_FLIGHT_KEY,
                    "incomingFlightKey",
                    CoreFieldType::Uint,
                ),
                (
                    OUTGOING_FLIGHT_KEY,
                    "outgoingFlightKey",
                    CoreFieldType::Uint,
                ),
                (ZOOM, "zoom", CoreFieldType::Uint),
                // A bool, as the runtime defines it; the runtime's own
                // definition (ported above) is the one that applies.
                (TRANSFERS, "transfers", CoreFieldType::Bool),
            ],
        ),
    ] {
        type_symbols_by_key
            .entry(kind)
            .or_insert_with(|| format!("{name}Base"));
        let allowed = type_allowed_property_keys.entry(kind).or_default();
        allowed.extend([4, 5]);
        for (key, property, field_type) in properties {
            allowed.insert(key);
            property_symbols_by_key
                .entry(key)
                .or_insert_with(|| format!("{name}Base::{property}PropertyKey"));
            property_field_types
                .entry(key)
                .or_insert(PropertyFieldTypeMetadata {
                    field_type,
                    header_compatible: true,
                });
        }
    }
    let type_keys = type_symbols_by_key.keys().copied().collect();
    let property_keys = property_symbols_by_key.keys().copied().collect();

    RegistryTables {
        type_keys,
        property_keys,
        type_symbols_by_key,
        property_symbols_by_key,
        property_field_types,
        type_allowed_property_keys,
        augmentation_keys,
    }
}

/// Why an augmentation, a fork-band property the runtime adds to an upstream
/// type, cannot take `key` for `symbol`: `key` is an upstream property key,
/// or `present` already binds it to another symbol. None when it may.
fn augmentation_conflict(
    key: u16,
    symbol: &str,
    upstream: &[(&str, u16)],
    present: &BTreeMap<u16, String>,
) -> Option<String> {
    if let Some((owner, _)) = upstream.iter().find(|(_, upstream_key)| *upstream_key == key) {
        return Some(format!(
            "augmentation {symbol} collides with upstream property {owner} on key {key}"
        ));
    }
    match present.get(&key) {
        Some(owner) if owner != symbol => Some(format!(
            "augmentation {symbol} collides with {owner} on key {key}"
        )),
        _ => None,
    }
}

/// Whether `property_key` is an augmentation: a fork-band property the
/// runtime adds to an upstream type (UNIV-5820).
pub fn is_augmentation_property_key(property_key: u16) -> bool {
    registry_tables().augmentation_keys.contains(&property_key)
}

pub fn is_known_type_key(type_key: u16) -> bool {
    registry_tables().type_keys.contains(&type_key)
}

pub fn is_known_property_key(property_key: u16) -> bool {
    registry_tables().property_keys.contains(&property_key)
}

pub fn property_field_type_metadata(property_key: u16) -> Option<PropertyFieldTypeMetadata> {
    registry_tables()
        .property_field_types
        .get(&property_key)
        .copied()
}

pub fn is_property_key_allowed_for_type(type_key: u16, property_key: u16) -> bool {
    registry_tables()
        .type_allowed_property_keys
        .get(&type_key)
        .map(|keys| keys.contains(&property_key))
        .unwrap_or(false)
}

pub fn type_symbol_for_key(type_key: u16) -> Option<String> {
    registry_tables()
        .type_symbols_by_key
        .get(&type_key)
        .cloned()
}

pub fn property_symbol_for_key(property_key: u16) -> Option<String> {
    registry_tables()
        .property_symbols_by_key
        .get(&property_key)
        .cloned()
}

pub fn all_type_registry_entries() -> Vec<RegistryTypeEntry> {
    registry_tables()
        .type_symbols_by_key
        .iter()
        .map(|(key, symbol)| RegistryTypeEntry {
            key: *key,
            symbol: symbol.clone(),
        })
        .collect()
}

pub fn all_property_registry_entries() -> Vec<RegistryPropertyEntry> {
    registry_tables()
        .property_symbols_by_key
        .iter()
        .map(|(key, symbol)| {
            let metadata = property_field_type_metadata(*key);
            RegistryPropertyEntry {
                key: *key,
                symbol: symbol.clone(),
                field_type: metadata.map(|item| item.field_type),
                header_compatible: metadata.map(|item| item.header_compatible).unwrap_or(false),
            }
        })
        .collect()
}

pub fn derive_header_property_field_types(
    objects: &[RuntimeObjectRecord],
) -> BTreeMap<u16, HeaderFieldType> {
    let mut field_types = BTreeMap::new();

    for object in objects {
        for property in &object.properties {
            let Some(metadata) = property_field_type_metadata(property.key) else {
                continue;
            };

            // An augmentation bool lists as a uint, as upstream's own writer
            // lists every bool (`riv_bytes.hpp:26`): a reader that predates it
            // finds its type here and skips the key. A bool's one byte is a
            // uint's 0 or 1. Upstream bools every reader knows stay out.
            if metadata.field_type == CoreFieldType::Bool
                && is_augmentation_property_key(property.key)
            {
                field_types.insert(property.key, HeaderFieldType::Uint);
                continue;
            }

            if !metadata.header_compatible {
                continue;
            }

            let Some(header_type) = metadata.field_type.to_header_field_type() else {
                continue;
            };

            field_types.insert(property.key, header_type);
        }
    }

    field_types
}

pub fn derive_decode_fallback_property_field_types(
    objects: &[RuntimeObjectRecord],
) -> BTreeMap<u16, DecodeFieldType> {
    let mut field_types = BTreeMap::new();

    for object in objects {
        for property in &object.properties {
            let Some(metadata) = property_field_type_metadata(property.key) else {
                continue;
            };

            field_types.insert(property.key, metadata.field_type.to_decode_field_type());
        }
    }

    field_types
}

#[cfg(test)]
mod tests {
    use crate::{RuntimeProperty, RuntimePropertyValue};

    use super::*;

    #[test]
    fn video_extensions_have_runtime_wire_types_and_inherited_asset_properties() {
        assert!(is_known_type_key(60000));
        assert!(is_known_type_key(60001));
        assert!(is_property_key_allowed_for_type(60000, 203));
        assert!(is_property_key_allowed_for_type(60000, 204));
        assert!(is_property_key_allowed_for_type(60000, 60000));
        assert!(!is_property_key_allowed_for_type(60000, 60003));
        assert!(is_property_key_allowed_for_type(60001, 60003));
        assert_eq!(
            property_field_type_metadata(60000).unwrap().field_type,
            CoreFieldType::String
        );
        assert_eq!(
            property_field_type_metadata(60003).unwrap().field_type,
            CoreFieldType::Uint
        );
        assert_eq!(
            property_field_type_metadata(60006).unwrap().field_type,
            CoreFieldType::Double
        );
    }

    /// Nuxie's TextStyleDecoration (60002) publishes its `line` (60022) as a
    /// typed header entry, so readers that predate the type skip the record.
    #[test]
    fn text_style_decoration_extension_publishes_a_typed_line() {
        assert!(is_known_type_key(60002));
        assert!(is_property_key_allowed_for_type(60002, 4));
        assert!(is_property_key_allowed_for_type(60002, 5));
        assert!(is_property_key_allowed_for_type(60002, 60022));
        assert!(!is_property_key_allowed_for_type(137, 60022));
        let objects = vec![RuntimeObjectRecord {
            type_key: 60002,
            properties: vec![
                RuntimeProperty {
                    key: 5,
                    value: RuntimePropertyValue::Uint(2),
                },
                RuntimeProperty {
                    key: 60022,
                    value: RuntimePropertyValue::Uint(1),
                },
            ],
        }];
        let header = crate::RuntimeHeaderInput {
            property_field_types: derive_header_property_field_types(&objects),
            major_version: 7,
            minor_version: 2,
            file_id: 0,
        };
        assert_eq!(
            header.property_field_types.get(&60022),
            Some(&HeaderFieldType::Uint)
        );
        let bytes = crate::encode_riv_file(&header, &objects).unwrap();
        let decoded = crate::validate_riv_roundtrip(
            &bytes,
            &derive_decode_fallback_property_field_types(&objects),
        )
        .expect("a decoration survives publication validation");
        assert_eq!(decoded.to_runtime_object_records(), objects);
    }

    #[test]
    fn published_global_view_model_roundtrips_its_native_marker() {
        // Native ViewModel is 435; inherited name is 557 and viewModelType is
        // uint 981. The editor publishes globals with marker 2.
        let objects = vec![RuntimeObjectRecord {
            type_key: 435,
            properties: vec![
                RuntimeProperty {
                    key: 557,
                    value: RuntimePropertyValue::String("env".into()),
                },
                RuntimeProperty {
                    key: 981,
                    value: RuntimePropertyValue::Uint(2),
                },
            ],
        }];
        let header = crate::RuntimeHeaderInput {
            property_field_types: derive_header_property_field_types(&objects),
            major_version: 7,
            minor_version: 2,
            file_id: 0,
        };
        let bytes = crate::encode_riv_file(&header, &objects).unwrap();
        let decoded = crate::validate_riv_roundtrip(
            &bytes,
            &derive_decode_fallback_property_field_types(&objects),
        )
        .expect("published global must retain its native marker through validation");
        assert_eq!(decoded.to_runtime_object_records(), objects);
        assert_eq!(header.property_field_types.get(&981), Some(&HeaderFieldType::Uint));
        let metadata = property_field_type_metadata(981).unwrap();
        assert_eq!(metadata.field_type, CoreFieldType::Uint);
        assert!(metadata.header_compatible);
        assert!(is_property_key_allowed_for_type(435, 557));
        assert!(is_property_key_allowed_for_type(435, 981));
        assert!(!is_property_key_allowed_for_type(429, 981));
    }

    #[test]
    fn component_origin_roundtrips_both_axes_and_inherited_fields() {
        // Pinned upstream ComponentOriginBase (39afeca4): 1039, doubles 1040/1041.
        let objects = vec![RuntimeObjectRecord {
            type_key: 1039,
            properties: vec![
                RuntimeProperty {
                    key: 4,
                    value: RuntimePropertyValue::String("Pivot".into()),
                },
                RuntimeProperty {
                    key: 5,
                    value: RuntimePropertyValue::Uint(1),
                },
                RuntimeProperty {
                    key: 1040,
                    value: RuntimePropertyValue::Double(0.25),
                },
                RuntimeProperty {
                    key: 1041,
                    value: RuntimePropertyValue::Double(0.75),
                },
            ],
        }];
        let header = crate::RuntimeHeaderInput {
            property_field_types: derive_header_property_field_types(&objects),
            major_version: 7,
            minor_version: 2,
            file_id: 0,
        };
        let bytes = crate::encode_riv_file(&header, &objects).unwrap();
        let decoded = crate::validate_riv_roundtrip(
            &bytes,
            &derive_decode_fallback_property_field_types(&objects),
        )
        .expect("upstream ComponentOrigin must survive publication validation");
        assert_eq!(decoded.to_runtime_object_records(), objects);
        assert!(is_known_type_key(1039));
        for property in &objects[0].properties {
            assert!(is_property_key_allowed_for_type(1039, property.key));
        }
        for key in [1040, 1041] {
            assert_eq!(
                property_field_type_metadata(key).unwrap().field_type,
                CoreFieldType::Double
            );
            assert_eq!(
                header.property_field_types.get(&key),
                Some(&HeaderFieldType::Double)
            );
        }
        assert!(!is_property_key_allowed_for_type(1039, 7));
    }

    #[test]
    fn generated_registry_contains_minimal_artboard_keys() {
        assert!(is_known_type_key(23));
        assert!(is_known_type_key(1));
        assert!(is_known_property_key(4));
        assert!(is_known_property_key(7));
        assert!(is_known_property_key(8));
        assert!(is_property_key_allowed_for_type(1, 4));
        assert!(!is_property_key_allowed_for_type(23, 4));
        assert_eq!(type_symbol_for_key(23).as_deref(), Some("BackboardBase"));
        assert_eq!(
            property_symbol_for_key(4).as_deref(),
            Some("ComponentBase::namePropertyKey")
        );
    }

    #[test]
    fn text_word_break_roundtrips_with_its_upstream_wire_type() {
        // Upstream TextBase: wordBreakValue is uint key 446, beside wrapValue 683.
        let objects = vec![RuntimeObjectRecord {
            type_key: 134,
            properties: vec![
                RuntimeProperty {
                    key: 683,
                    value: RuntimePropertyValue::Uint(0),
                },
                RuntimeProperty {
                    key: 446,
                    value: RuntimePropertyValue::Uint(1),
                },
            ],
        }];
        for property in &objects[0].properties {
            assert!(is_property_key_allowed_for_type(134, property.key));
        }
        let header = crate::RuntimeHeaderInput {
            major_version: 7,
            minor_version: 0,
            file_id: 1,
            property_field_types: derive_header_property_field_types(&objects),
        };
        assert_eq!(
            header.property_field_types.get(&446),
            Some(&HeaderFieldType::Uint)
        );
        let bytes = crate::encode_riv_file(&header, &objects).unwrap();
        crate::validate_riv_roundtrip(&bytes, &BTreeMap::new()).unwrap();
    }

    #[test]
    fn native_input_alignment_and_obscuring_roundtrip_with_upstream_wire_types() {
        // Upstream TextInputBase: alignment is uint; obscured is a bool, which
        // cannot be represented in the file header's two-bit field-type table.
        let objects = vec![RuntimeObjectRecord {
            type_key: 569,
            properties: vec![
                RuntimeProperty { key: 222, value: RuntimePropertyValue::Uint(2) },
                RuntimeProperty { key: 1094, value: RuntimePropertyValue::Uint(1) },
                RuntimeProperty { key: 1095, value: RuntimePropertyValue::Bool(true) },
            ],
        }];
        for property in &objects[0].properties {
            assert!(is_property_key_allowed_for_type(569, property.key));
        }
        let header = crate::RuntimeHeaderInput {
            major_version: 7,
            minor_version: 0,
            file_id: 1,
            property_field_types: derive_header_property_field_types(&objects),
        };
        assert_eq!(header.property_field_types.get(&222), Some(&HeaderFieldType::Uint));
        assert_eq!(header.property_field_types.get(&1094), Some(&HeaderFieldType::Uint));
        assert!(!header.property_field_types.contains_key(&1095));
        let bytes = crate::encode_riv_file(&header, &objects).unwrap();
        crate::validate_riv_roundtrip(&bytes, &BTreeMap::new()).unwrap();
    }

    /// R1 (UNIV-5820): an augmentation is known where the runtime reads it.
    /// The runtime's StateTransition (65) carries the fork-band bool
    /// `isHold`, which BlendStateTransition (78) inherits and AnimationState
    /// (61) does not; the registry allows it on both, as a Bool, under its
    /// schema symbol, and keeps the upstream keys it extends.
    #[test]
    fn an_augmentation_is_known_on_its_upstream_type_and_its_children() {
        let is_hold = nux_schema::generated::DEFINITIONS
            .iter()
            .find(|definition| definition.type_key.int == 65)
            .and_then(|definition| definition.properties.iter().find(|property| property.name == "isHold"))
            .expect("the runtime's StateTransition carries isHold");
        let key = is_hold.key.int;
        assert!(key >= 60000, "isHold is in the fork band: {key}");
        assert!(matches!(is_hold.runtime_type, nux_schema::FieldKind::Bool));
        for type_key in [65, 78] {
            assert!(nux_schema::object_supports_property(type_key, key), "the runtime reads {key} on {type_key}");
        }
        assert!(!nux_schema::object_supports_property(61, key));
        // The positive control: the upstream set the augmentation extends
        // still holds StateTransition's own keys.
        for type_key in [65, 78] {
            for upstream in [151, 152] {
                assert!(is_property_key_allowed_for_type(type_key, upstream), "{upstream} stays allowed on {type_key}");
            }
        }
        for type_key in [65, 78] {
            assert!(is_property_key_allowed_for_type(type_key, key), "{key} is allowed on {type_key}");
        }
        assert!(!is_property_key_allowed_for_type(61, key), "{key} is not allowed on AnimationState");
        assert_eq!(
            property_field_type_metadata(key).map(|metadata| metadata.field_type),
            Some(CoreFieldType::Bool)
        );
        assert_eq!(property_symbol_for_key(key).as_deref(), Some("StateTransitionBase::isHoldPropertyKey"));
    }

    /// R2 (UNIV-5820): an augmentation bool lists in the file's property
    /// table as a uint, as upstream's own writer lists every bool
    /// (`riv_bytes.hpp:26`), so a reader that predates it skips the key
    /// (LM:89); the round trip reads it back as a bool. An upstream bool
    /// every reader knows (TextInput's `obscured`, 1095) stays out of the
    /// table. The augmentations are 60023 and ArtboardComponentList's
    /// `rowArtboardId` (60024, a uint, from the runtime's keyed list rows,
    /// UNIV-6616).
    #[test]
    fn an_augmentation_bool_lists_as_uint_and_no_other_bool_does() {
        let objects = vec![
            RuntimeObjectRecord {
                type_key: 569,
                properties: vec![
                    RuntimeProperty { key: 222, value: RuntimePropertyValue::Uint(2) },
                    RuntimeProperty { key: 1094, value: RuntimePropertyValue::Uint(1) },
                    RuntimeProperty { key: 1095, value: RuntimePropertyValue::Bool(true) },
                ],
            },
            RuntimeObjectRecord {
                type_key: 65,
                properties: vec![
                    RuntimeProperty { key: 151, value: RuntimePropertyValue::Uint(0) },
                    RuntimeProperty { key: 60023, value: RuntimePropertyValue::Bool(true) },
                ],
            },
        ];
        let header = crate::RuntimeHeaderInput {
            major_version: 7,
            minor_version: 0,
            file_id: 1,
            property_field_types: derive_header_property_field_types(&objects),
        };
        assert_eq!(
            header.property_field_types.get(&60023),
            Some(&HeaderFieldType::Uint),
            "isHold lists in the property table as a uint: {:?}",
            header.property_field_types
        );
        assert!(!header.property_field_types.contains_key(&1095), "an upstream bool stays out of the table");
        let bytes = crate::encode_riv_file(&header, &objects).unwrap();
        let decoded = crate::validate_riv_roundtrip(
            &bytes,
            &derive_decode_fallback_property_field_types(&objects),
        )
        .expect("a hold survives publication validation");
        assert_eq!(decoded.to_runtime_object_records(), objects, "isHold reads back as Bool(true)");
        let augmentations: BTreeSet<u16> = all_property_registry_entries()
            .iter()
            .map(|entry| entry.key)
            .filter(|key| is_augmentation_property_key(*key))
            .collect();
        assert_eq!(
            augmentations,
            BTreeSet::from([60023, 60024, 60026, 60050, 60052, 60053, 60054]),
            "the augmentations are isHold (60023), rowArtboardId (60024), isPageRows (60026), pressable (60050), blendMode (60052), mixValue (60053), and mixInputId (60054)"
        );
    }

    /// R3 (UNIV-5820): an augmentation may not take an upstream key, nor a
    /// key the registry already binds to another symbol. A free fork-band
    /// key passes, and so does the key already bound to the same symbol.
    #[test]
    fn an_augmentation_may_not_reuse_an_upstream_or_nuxie_key() {
        let symbol = "StateTransitionBase::isHoldPropertyKey";
        let none = BTreeMap::new();
        // The positive control: a free key passes.
        assert_eq!(augmentation_conflict(60999, symbol, generated::PROPERTY_KEYS, &none), None);
        let present = BTreeMap::from([(60023, symbol.to_string())]);
        assert_eq!(augmentation_conflict(60023, symbol, generated::PROPERTY_KEYS, &present), None);
        // 151 is StateTransition's own upstream key (stateToId).
        let upstream = generated::PROPERTY_KEYS
            .iter()
            .find(|(_, key)| *key == 151)
            .map(|(name, _)| *name)
            .expect("151 is an upstream key");
        match augmentation_conflict(151, symbol, generated::PROPERTY_KEYS, &none) {
            Some(message) if message.contains("151") && message.contains(upstream) && message.contains(symbol) => {}
            other => panic!("an augmentation on upstream key 151 is refused naming both owners, got {other:?}"),
        }
        let bound = BTreeMap::from([(60023, "VideoBase::otherPropertyKey".to_string())]);
        match augmentation_conflict(60023, symbol, generated::PROPERTY_KEYS, &bound) {
            Some(message)
                if message.contains("60023")
                    && message.contains("VideoBase::otherPropertyKey")
                    && message.contains(symbol) => {}
            other => panic!("an augmentation on a key bound to another symbol is refused naming both, got {other:?}"),
        }
    }

    #[test]
    fn bitmap_cache_roundtrips_with_upstream_wire_types() {
        // Upstream BitmapCacheBase (a4dbc3ff): resolution is a double and
        // cacheFlags a uint; cacheEnabled and dither are bool bits of
        // cacheFlags that no file stores on their own.
        assert!(is_known_type_key(136));
        let objects = vec![RuntimeObjectRecord {
            type_key: 136,
            properties: vec![
                RuntimeProperty { key: 417, value: RuntimePropertyValue::Double(2.0) },
                RuntimeProperty { key: 418, value: RuntimePropertyValue::Uint(3) },
            ],
        }];
        for key in [417, 418] {
            assert!(is_property_key_allowed_for_type(136, key), "key {key}");
        }
        // The bool bits are written through cacheFlags, never on their own.
        for key in [419, 420] {
            assert!(!is_property_key_allowed_for_type(136, key), "key {key}");
        }
        let header = crate::RuntimeHeaderInput {
            major_version: 7,
            minor_version: 0,
            file_id: 1,
            property_field_types: derive_header_property_field_types(&objects),
        };
        assert_eq!(header.property_field_types.get(&417), Some(&HeaderFieldType::Double));
        assert_eq!(header.property_field_types.get(&418), Some(&HeaderFieldType::Uint));
        let bytes = crate::encode_riv_file(&header, &objects).unwrap();
        crate::validate_riv_roundtrip(&bytes, &BTreeMap::new()).unwrap();
    }

    #[test]
    fn derive_header_and_fallback_field_types_respects_metadata_compatibility() {
        let objects = vec![RuntimeObjectRecord {
            type_key: 92,
            properties: vec![
                RuntimeProperty {
                    key: 582, // CoreBytesType, not header-compatible.
                    value: RuntimePropertyValue::Bytes(vec![0x01, 0x02, 0x03]),
                },
                RuntimeProperty {
                    key: 895, // CoreBoolType, not header-compatible.
                    value: RuntimePropertyValue::Bool(true),
                },
                RuntimeProperty {
                    key: 907, // CoreDoubleType, header-compatible.
                    value: RuntimePropertyValue::Double(1.0),
                },
            ],
        }];

        let header_types = derive_header_property_field_types(&objects);
        assert_eq!(header_types.get(&907), Some(&HeaderFieldType::Double));
        assert!(!header_types.contains_key(&582));
        assert!(!header_types.contains_key(&895));

        let fallback_types = derive_decode_fallback_property_field_types(&objects);
        assert_eq!(fallback_types.get(&582), Some(&DecodeFieldType::Bytes));
        assert_eq!(fallback_types.get(&895), Some(&DecodeFieldType::Bool));
        assert_eq!(fallback_types.get(&907), Some(&DecodeFieldType::Double));
    }

    #[test]
    fn property_registry_metadata_excludes_callback_only_properties() {
        let entries = all_property_registry_entries();

        let name_entry = entries
            .iter()
            .find(|entry| entry.key == 4)
            .expect("component name key should exist");
        assert_eq!(name_entry.field_type, Some(CoreFieldType::String));
        assert!(name_entry.header_compatible);

        let missing_metadata: Vec<&str> = entries
            .iter()
            .filter(|entry| entry.field_type.is_none())
            .map(|entry| entry.symbol.as_str())
            .collect();
        assert_eq!(
            missing_metadata,
            vec![
                "EventBase::triggerPropertyKey",
                "NestedTriggerBase::firePropertyKey",
                "CustomPropertyTriggerBase::firePropertyKey",
                "ViewModelInstanceTriggerBase::firePropertyKey",
            ]
        );
    }
}
