use std::collections::BTreeMap;

use crate::{
    encode_riv_file, HeaderFieldType, RivEncodeError, RuntimeHeaderInput, RuntimeObjectRecord,
    RuntimeProperty, RuntimePropertyValue,
};

pub const BACKBOARD_TYPE_KEY: u16 = 23;
pub const ARTBOARD_TYPE_KEY: u16 = 1;

pub const COMPONENT_NAME_PROPERTY_KEY: u16 = 4;
pub const LAYOUT_WIDTH_PROPERTY_KEY: u16 = 7;
pub const LAYOUT_HEIGHT_PROPERTY_KEY: u16 = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct MinimalArtboardSpec {
    pub major_version: u32,
    pub minor_version: u32,
    pub file_id: u32,
    pub artboard_name: String,
    pub width: f32,
    pub height: f32,
}

impl Default for MinimalArtboardSpec {
    fn default() -> Self {
        Self {
            major_version: 7,
            minor_version: 0,
            file_id: 1,
            artboard_name: "My Artboard".to_string(),
            width: 1920.0,
            height: 1080.0,
        }
    }
}

pub fn build_minimal_artboard_riv(spec: &MinimalArtboardSpec) -> Result<Vec<u8>, RivEncodeError> {
    let header = RuntimeHeaderInput {
        major_version: spec.major_version,
        minor_version: spec.minor_version,
        file_id: spec.file_id,
        property_field_types: BTreeMap::new(),
    };
    let objects = minimal_artboard_object_records(spec);
    encode_riv_file(&header, &objects)
}

pub fn minimal_artboard_object_records(spec: &MinimalArtboardSpec) -> Vec<RuntimeObjectRecord> {
    vec![
        RuntimeObjectRecord {
            type_key: BACKBOARD_TYPE_KEY,
            properties: vec![],
        },
        RuntimeObjectRecord {
            type_key: ARTBOARD_TYPE_KEY,
            properties: vec![
                RuntimeProperty {
                    key: COMPONENT_NAME_PROPERTY_KEY,
                    value: RuntimePropertyValue::String(spec.artboard_name.clone()),
                },
                RuntimeProperty {
                    key: LAYOUT_WIDTH_PROPERTY_KEY,
                    value: RuntimePropertyValue::Double(spec.width),
                },
                RuntimeProperty {
                    key: LAYOUT_HEIGHT_PROPERTY_KEY,
                    value: RuntimePropertyValue::Double(spec.height),
                },
            ],
        },
    ]
}

pub fn minimal_property_field_types() -> BTreeMap<u16, HeaderFieldType> {
    let mut properties = BTreeMap::new();
    properties.insert(COMPONENT_NAME_PROPERTY_KEY, HeaderFieldType::String);
    properties.insert(LAYOUT_WIDTH_PROPERTY_KEY, HeaderFieldType::Double);
    properties.insert(LAYOUT_HEIGHT_PROPERTY_KEY, HeaderFieldType::Double);
    properties
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_minimal_riv_matches_expected_bytes() {
        let spec = MinimalArtboardSpec::default();
        let bytes = build_minimal_artboard_riv(&spec).expect("minimal riv should encode");

        assert_eq!(
            bytes,
            vec![
                0x52, 0x49, 0x56, 0x45, // RIVE
                0x07, 0x00, 0x01, 0x00, // major, minor, file_id, empty toc
                0x17, 0x00, // backboard
                0x01, // artboard
                0x04, 0x0b, 0x4d, 0x79, 0x20, 0x41, 0x72, 0x74, 0x62, 0x6f, 0x61, 0x72,
                0x64, // name
                0x07, 0x00, 0x00, 0xf0, 0x44, // width (1920)
                0x08, 0x00, 0x00, 0x87, 0x44, // height (1080)
                0x00, // artboard terminator
            ]
        );
    }

    #[test]
    fn minimal_property_field_types_map_is_expected() {
        let map = minimal_property_field_types();
        assert_eq!(
            map.get(&COMPONENT_NAME_PROPERTY_KEY),
            Some(&HeaderFieldType::String)
        );
        assert_eq!(
            map.get(&LAYOUT_WIDTH_PROPERTY_KEY),
            Some(&HeaderFieldType::Double)
        );
        assert_eq!(
            map.get(&LAYOUT_HEIGHT_PROPERTY_KEY),
            Some(&HeaderFieldType::Double)
        );
    }
}
