use std::collections::BTreeMap;

use crate::minimal::{
    ARTBOARD_TYPE_KEY, BACKBOARD_TYPE_KEY, COMPONENT_NAME_PROPERTY_KEY, LAYOUT_HEIGHT_PROPERTY_KEY,
    LAYOUT_WIDTH_PROPERTY_KEY,
};
use crate::{
    encode_riv_file, RivEncodeError, RuntimeHeaderInput, RuntimeObjectRecord, RuntimeProperty,
    RuntimePropertyValue,
};

pub const SCRIPT_ASSET_TYPE_KEY: u16 = 529;
pub const FILE_ASSET_CONTENTS_TYPE_KEY: u16 = 106;

pub const ASSET_NAME_PROPERTY_KEY: u16 = 203;
pub const FILE_ASSET_ID_PROPERTY_KEY: u16 = 204;
pub const FILE_ASSET_CONTENTS_BYTES_PROPERTY_KEY: u16 = 212;
pub const SCRIPT_ASSET_IS_MODULE_PROPERTY_KEY: u16 = 914;

/// Unsigned `SignedContentHeader` flags byte: version 0, isSigned bit clear.
/// The runtime treats such content as valid-but-unverified; a host must
/// explicitly opt in to register it (e.g. rive-ios
/// `RiveScriptRuntime.allowsUnverifiedScripts`).
const UNSIGNED_CONTENT_HEADER_FLAGS: u8 = 0x00;

/// Spec for a deterministic `.riv` fixture that carries one in-band Luau
/// script module alongside a minimal Backboard + Artboard. Used to exercise
/// host script-module bridging (e.g. `require("nuxie")`) on real runtimes.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptedModuleRivSpec {
    pub major_version: u32,
    pub minor_version: u32,
    pub file_id: u32,
    pub artboard_name: String,
    pub width: f32,
    pub height: f32,
    pub module_name: String,
    /// Raw Luau bytecode (no SignedContentHeader); it is wrapped unsigned.
    pub bytecode: Vec<u8>,
    pub is_module: bool,
}

impl Default for ScriptedModuleRivSpec {
    fn default() -> Self {
        Self {
            major_version: 7,
            minor_version: 0,
            file_id: 1,
            artboard_name: "Scripted".to_string(),
            width: 390.0,
            height: 844.0,
            module_name: "fixture_script".to_string(),
            bytecode: Vec::new(),
            is_module: true,
        }
    }
}

pub fn build_scripted_module_riv(spec: &ScriptedModuleRivSpec) -> Result<Vec<u8>, RivEncodeError> {
    let header = RuntimeHeaderInput {
        major_version: spec.major_version,
        minor_version: spec.minor_version,
        file_id: spec.file_id,
        property_field_types: BTreeMap::new(),
    };
    let objects = scripted_module_object_records(spec);
    encode_riv_file(&header, &objects)
}

pub fn scripted_module_object_records(spec: &ScriptedModuleRivSpec) -> Vec<RuntimeObjectRecord> {
    let mut contents = Vec::with_capacity(spec.bytecode.len() + 1);
    contents.push(UNSIGNED_CONTENT_HEADER_FLAGS);
    contents.extend_from_slice(&spec.bytecode);

    vec![
        RuntimeObjectRecord {
            type_key: BACKBOARD_TYPE_KEY,
            properties: vec![],
        },
        RuntimeObjectRecord {
            type_key: SCRIPT_ASSET_TYPE_KEY,
            properties: vec![
                RuntimeProperty {
                    key: ASSET_NAME_PROPERTY_KEY,
                    value: RuntimePropertyValue::String(spec.module_name.clone()),
                },
                RuntimeProperty {
                    key: FILE_ASSET_ID_PROPERTY_KEY,
                    value: RuntimePropertyValue::Uint(1),
                },
                RuntimeProperty {
                    key: SCRIPT_ASSET_IS_MODULE_PROPERTY_KEY,
                    value: RuntimePropertyValue::Bool(spec.is_module),
                },
            ],
        },
        RuntimeObjectRecord {
            type_key: FILE_ASSET_CONTENTS_TYPE_KEY,
            properties: vec![RuntimeProperty {
                key: FILE_ASSET_CONTENTS_BYTES_PROPERTY_KEY,
                value: RuntimePropertyValue::Bytes(contents),
            }],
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripted_module_riv_encodes_expected_object_stream() {
        let spec = ScriptedModuleRivSpec {
            module_name: "m".to_string(),
            bytecode: vec![0xAA, 0xBB],
            artboard_name: "A".to_string(),
            width: 1.0,
            height: 1.0,
            ..Default::default()
        };
        let bytes = build_scripted_module_riv(&spec).expect("scripted riv should encode");

        assert_eq!(
            bytes,
            vec![
                0x52, 0x49, 0x56, 0x45, // RIVE
                0x07, 0x00, 0x01, 0x00, // major, minor, file_id, empty toc
                0x17, 0x00, // backboard
                0x91, 0x04, // script asset (529 varuint)
                0xcb, 0x01, 0x01, 0x6d, // name (203) "m"
                0xcc, 0x01, 0x01, // assetId (204) = 1
                0x92, 0x07, 0x01, // isModule (914) = true
                0x00, // script asset terminator
                0x6a, // file asset contents (106)
                0xd4, 0x01, 0x03, 0x00, 0xAA, 0xBB, // bytes (212): unsigned header + bytecode
                0x00, // contents terminator
                0x01, // artboard
                0x04, 0x01, 0x41, // name "A"
                0x07, 0x00, 0x00, 0x80, 0x3f, // width (1.0)
                0x08, 0x00, 0x00, 0x80, 0x3f, // height (1.0)
                0x00, // artboard terminator
            ]
        );
    }

    #[test]
    fn scripted_module_records_wrap_bytecode_unsigned() {
        let spec = ScriptedModuleRivSpec {
            bytecode: vec![1, 2, 3],
            ..Default::default()
        };
        let records = scripted_module_object_records(&spec);
        let contents = &records[2];
        assert_eq!(contents.type_key, FILE_ASSET_CONTENTS_TYPE_KEY);
        match &contents.properties[0].value {
            RuntimePropertyValue::Bytes(bytes) => {
                assert_eq!(bytes[0], 0x00);
                assert_eq!(&bytes[1..], &[1, 2, 3]);
            }
            other => panic!("expected bytes property, got {other:?}"),
        }
    }
}
