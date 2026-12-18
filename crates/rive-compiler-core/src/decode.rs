use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    encode_riv_file, property_field_type_metadata, HeaderFieldType, RivEncodeError,
    RuntimeHeaderInput, RuntimeObjectRecord, RuntimeProperty, RuntimePropertyValue,
    RUNTIME_HEADER_FINGERPRINT,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DecodeFieldType {
    Uint,
    String,
    Double,
    Color,
    Bool,
    Bytes,
}

impl From<HeaderFieldType> for DecodeFieldType {
    fn from(value: HeaderFieldType) -> Self {
        match value {
            HeaderFieldType::Uint => Self::Uint,
            HeaderFieldType::String => Self::String,
            HeaderFieldType::Double => Self::Double,
            HeaderFieldType::Color => Self::Color,
        }
    }
}

impl DecodeFieldType {
    fn as_header_field_type(self) -> Option<HeaderFieldType> {
        match self {
            Self::Uint => Some(HeaderFieldType::Uint),
            Self::String => Some(HeaderFieldType::String),
            Self::Double => Some(HeaderFieldType::Double),
            Self::Color => Some(HeaderFieldType::Color),
            Self::Bool | Self::Bytes => None,
        }
    }
}

pub fn decode_field_types_from_header_field_types(
    header_types: &BTreeMap<u16, HeaderFieldType>,
) -> BTreeMap<u16, DecodeFieldType> {
    header_types
        .iter()
        .map(|(key, field_type)| (*key, (*field_type).into()))
        .collect()
}

fn decode_field_type_for_property(
    header_types: &BTreeMap<u16, DecodeFieldType>,
    fallback_types: &BTreeMap<u16, DecodeFieldType>,
    property_key: u16,
) -> Option<DecodeFieldType> {
    if let Some(metadata) = property_field_type_metadata(property_key) {
        let registry_type = metadata.field_type.to_decode_field_type();
        if matches!(
            registry_type,
            DecodeFieldType::Bool | DecodeFieldType::Bytes
        ) {
            return Some(registry_type);
        }
    }

    header_types
        .get(&property_key)
        .copied()
        .or_else(|| fallback_types.get(&property_key).copied())
        .or_else(|| {
            property_field_type_metadata(property_key)
                .map(|metadata| metadata.field_type.to_decode_field_type())
        })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodedRuntimeHeader {
    pub major_version: u32,
    pub minor_version: u32,
    pub file_id: u32,
    pub property_field_types: BTreeMap<u16, DecodeFieldType>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DecodedRuntimePropertyValue {
    Uint(u32),
    String(String),
    Double(f32),
    Color(u32),
    Bool(bool),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecodedRuntimeProperty {
    pub key: u16,
    pub value: DecodedRuntimePropertyValue,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecodedRuntimeObjectRecord {
    pub type_key: u16,
    pub properties: Vec<DecodedRuntimeProperty>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecodedRivFile {
    pub header: DecodedRuntimeHeader,
    pub objects: Vec<DecodedRuntimeObjectRecord>,
}

impl DecodedRuntimePropertyValue {
    fn to_runtime_property_value(&self) -> RuntimePropertyValue {
        match self {
            Self::Uint(value) => RuntimePropertyValue::Uint(*value),
            Self::String(value) => RuntimePropertyValue::String(value.clone()),
            Self::Double(value) => RuntimePropertyValue::Double(*value),
            Self::Color(value) => RuntimePropertyValue::Color(*value),
            Self::Bool(value) => RuntimePropertyValue::Bool(*value),
            Self::Bytes(value) => RuntimePropertyValue::Bytes(value.clone()),
        }
    }
}

impl DecodedRivFile {
    /// Converts the decoded header into encoder input.
    ///
    /// Drops `Bool`/`Bytes` entries from `property_field_types` (the 2-bit
    /// header ToC cannot represent them; `as_header_field_type` returns
    /// `None`). This is lossless for decoder-produced headers, which can only
    /// contain the four ToC-representable types — but callers that hand-patch
    /// `property_field_types` must not add Bool/Bytes keys and expect them to
    /// survive re-encoding.
    pub fn to_runtime_header_input(&self) -> RuntimeHeaderInput {
        let property_field_types = self
            .header
            .property_field_types
            .iter()
            .filter_map(|(key, field_type)| field_type.as_header_field_type().map(|it| (*key, it)))
            .collect();

        RuntimeHeaderInput {
            major_version: self.header.major_version,
            minor_version: self.header.minor_version,
            file_id: self.header.file_id,
            property_field_types,
        }
    }

    /// Converts decoded objects into encoder-input records, preserving the
    /// decoded property order. Note the encoder canonicalizes (sorts
    /// properties by key) and validates nothing about value-variant vs the
    /// key's declared field type — writing a mismatched variant desyncs the
    /// property stream for every downstream decoder. Typed authoring belongs
    /// to the nux-runtime authoring API
    /// (`specs/nux-runtime-authoring-api-spec.md`); treat raw record
    /// mutation as proof/tooling territory.
    pub fn to_runtime_object_records(&self) -> Vec<RuntimeObjectRecord> {
        self.objects
            .iter()
            .map(|object| RuntimeObjectRecord {
                type_key: object.type_key,
                properties: object
                    .properties
                    .iter()
                    .map(|property| RuntimeProperty {
                        key: property.key,
                        value: property.value.to_runtime_property_value(),
                    })
                    .collect(),
            })
            .collect()
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RivDecodeError {
    #[error("invalid runtime header fingerprint: expected 'RIVE' got {actual:?}")]
    InvalidFingerprint { actual: [u8; 4] },
    #[error("unexpected end of input while reading {context}")]
    UnexpectedEof { context: &'static str },
    #[error("varuint overflow while reading {context}")]
    VaruintOverflow { context: &'static str },
    #[error("value {value} out of range for {target}")]
    ValueOutOfRange { target: &'static str, value: u64 },
    #[error("unknown field type for property key {property_key} on object type {object_type_key}")]
    UnknownPropertyFieldType {
        object_type_key: u16,
        property_key: u16,
    },
    #[error("invalid utf-8 for property key {property_key}")]
    InvalidUtf8 { property_key: u16 },
    #[error("invalid bool value {value} for property key {property_key}")]
    InvalidBool { property_key: u16, value: u8 },
    #[error("failed to re-encode decoded riv payload: {source}")]
    Reencode { source: RivEncodeError },
    #[error(
        "decode/re-encode mismatch (original_len={original_len}, reencoded_len={reencoded_len})"
    )]
    RoundtripMismatch {
        original_len: usize,
        reencoded_len: usize,
    },
}

pub fn decode_riv_file(
    bytes: &[u8],
    fallback_property_field_types: &BTreeMap<u16, DecodeFieldType>,
) -> Result<DecodedRivFile, RivDecodeError> {
    let mut cursor = ByteCursor::new(bytes);
    let header = decode_runtime_header(&mut cursor)?;

    let mut objects = Vec::new();
    while !cursor.is_eof() {
        let type_key_raw = read_varuint_u64(&mut cursor, "object.type_key")?;
        let type_key =
            u16::try_from(type_key_raw).map_err(|_| RivDecodeError::ValueOutOfRange {
                target: "object.type_key",
                value: type_key_raw,
            })?;

        let mut properties = Vec::new();
        loop {
            let property_key_raw = read_varuint_u64(&mut cursor, "object.property_key")?;
            let property_key =
                u16::try_from(property_key_raw).map_err(|_| RivDecodeError::ValueOutOfRange {
                    target: "object.property_key",
                    value: property_key_raw,
                })?;
            if property_key == 0 {
                break;
            }

            let field_type = decode_field_type_for_property(
                &header.property_field_types,
                fallback_property_field_types,
                property_key,
            )
            .ok_or(RivDecodeError::UnknownPropertyFieldType {
                object_type_key: type_key,
                property_key,
            })?;

            let value = decode_property_value(&mut cursor, property_key, field_type)?;
            properties.push(DecodedRuntimeProperty {
                key: property_key,
                value,
            });
        }

        objects.push(DecodedRuntimeObjectRecord {
            type_key,
            properties,
        });
    }

    Ok(DecodedRivFile { header, objects })
}

pub fn validate_riv_roundtrip(
    bytes: &[u8],
    fallback_property_field_types: &BTreeMap<u16, DecodeFieldType>,
) -> Result<DecodedRivFile, RivDecodeError> {
    let decoded = decode_riv_file(bytes, fallback_property_field_types)?;
    let reencoded = encode_riv_file(
        &decoded.to_runtime_header_input(),
        &decoded.to_runtime_object_records(),
    )
    .map_err(|source| RivDecodeError::Reencode { source })?;

    if reencoded != bytes {
        return Err(RivDecodeError::RoundtripMismatch {
            original_len: bytes.len(),
            reencoded_len: reencoded.len(),
        });
    }

    Ok(decoded)
}

fn decode_runtime_header(
    cursor: &mut ByteCursor<'_>,
) -> Result<DecodedRuntimeHeader, RivDecodeError> {
    let fingerprint = cursor.read_exact(4, "runtime header fingerprint")?;
    if fingerprint != RUNTIME_HEADER_FINGERPRINT {
        return Err(RivDecodeError::InvalidFingerprint {
            actual: [
                fingerprint[0],
                fingerprint[1],
                fingerprint[2],
                fingerprint[3],
            ],
        });
    }

    let major_version_raw = read_varuint_u64(cursor, "header.major_version")?;
    let major_version =
        u32::try_from(major_version_raw).map_err(|_| RivDecodeError::ValueOutOfRange {
            target: "header.major_version",
            value: major_version_raw,
        })?;

    let minor_version_raw = read_varuint_u64(cursor, "header.minor_version")?;
    let minor_version =
        u32::try_from(minor_version_raw).map_err(|_| RivDecodeError::ValueOutOfRange {
            target: "header.minor_version",
            value: minor_version_raw,
        })?;

    let file_id_raw = read_varuint_u64(cursor, "header.file_id")?;
    let file_id = u32::try_from(file_id_raw).map_err(|_| RivDecodeError::ValueOutOfRange {
        target: "header.file_id",
        value: file_id_raw,
    })?;

    let mut property_keys = Vec::new();
    loop {
        let property_key_raw = read_varuint_u64(cursor, "header.property_key")?;
        let property_key =
            u16::try_from(property_key_raw).map_err(|_| RivDecodeError::ValueOutOfRange {
                target: "header.property_key",
                value: property_key_raw,
            })?;
        if property_key == 0 {
            break;
        }
        property_keys.push(property_key);
    }

    // rive-runtime reads one u32 for every 4 property field entries.
    let packed_word_count = property_keys.len().div_ceil(4);
    let mut packed_words = Vec::with_capacity(packed_word_count);
    for _ in 0..packed_word_count {
        let word_bytes = cursor.read_exact(4, "header.property_field_types.word")?;
        let word = u32::from_le_bytes([word_bytes[0], word_bytes[1], word_bytes[2], word_bytes[3]]);
        packed_words.push(word);
    }

    let mut property_field_types = BTreeMap::new();
    for (index, property_key) in property_keys.iter().copied().enumerate() {
        let word_index = index / 4;
        let bit_index = (index % 4) * 2;
        let word = packed_words[word_index];
        let field_index = ((word >> bit_index) & 0x03) as u8;
        let field_type = match field_index {
            0 => DecodeFieldType::Uint,
            1 => DecodeFieldType::String,
            2 => DecodeFieldType::Double,
            3 => DecodeFieldType::Color,
            _ => unreachable!("2-bit field indices are always 0..=3"),
        };
        property_field_types.insert(property_key, field_type);
    }

    Ok(DecodedRuntimeHeader {
        major_version,
        minor_version,
        file_id,
        property_field_types,
    })
}

fn decode_property_value(
    cursor: &mut ByteCursor<'_>,
    property_key: u16,
    field_type: DecodeFieldType,
) -> Result<DecodedRuntimePropertyValue, RivDecodeError> {
    match field_type {
        DecodeFieldType::Uint => {
            let value_raw = read_varuint_u64(cursor, "property.uint")?;
            let value = u32::try_from(value_raw).map_err(|_| RivDecodeError::ValueOutOfRange {
                target: "property.uint",
                value: value_raw,
            })?;
            Ok(DecodedRuntimePropertyValue::Uint(value))
        }
        DecodeFieldType::String => {
            let len_raw = read_varuint_u64(cursor, "property.string.length")?;
            let len = usize::try_from(len_raw).map_err(|_| RivDecodeError::ValueOutOfRange {
                target: "property.string.length",
                value: len_raw,
            })?;
            let bytes = cursor.read_exact(len, "property.string.bytes")?;
            let value = String::from_utf8(bytes.to_vec())
                .map_err(|_| RivDecodeError::InvalidUtf8 { property_key })?;
            Ok(DecodedRuntimePropertyValue::String(value))
        }
        DecodeFieldType::Double => {
            let bytes = cursor.read_exact(4, "property.double")?;
            Ok(DecodedRuntimePropertyValue::Double(f32::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3],
            ])))
        }
        DecodeFieldType::Color => {
            let bytes = cursor.read_exact(4, "property.color")?;
            Ok(DecodedRuntimePropertyValue::Color(u32::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3],
            ])))
        }
        DecodeFieldType::Bool => {
            let value = cursor.read_byte("property.bool")?;
            match value {
                0 => Ok(DecodedRuntimePropertyValue::Bool(false)),
                1 => Ok(DecodedRuntimePropertyValue::Bool(true)),
                _ => Err(RivDecodeError::InvalidBool {
                    property_key,
                    value,
                }),
            }
        }
        DecodeFieldType::Bytes => {
            let len_raw = read_varuint_u64(cursor, "property.bytes.length")?;
            let len = usize::try_from(len_raw).map_err(|_| RivDecodeError::ValueOutOfRange {
                target: "property.bytes.length",
                value: len_raw,
            })?;
            let bytes = cursor.read_exact(len, "property.bytes.data")?;
            Ok(DecodedRuntimePropertyValue::Bytes(bytes.to_vec()))
        }
    }
}

struct ByteCursor<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> ByteCursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn is_eof(&self) -> bool {
        self.offset >= self.bytes.len()
    }

    fn read_byte(&mut self, context: &'static str) -> Result<u8, RivDecodeError> {
        if self.offset >= self.bytes.len() {
            return Err(RivDecodeError::UnexpectedEof { context });
        }
        let byte = self.bytes[self.offset];
        self.offset += 1;
        Ok(byte)
    }

    fn read_exact(
        &mut self,
        len: usize,
        context: &'static str,
    ) -> Result<&'a [u8], RivDecodeError> {
        let end = self.offset.saturating_add(len);
        if end > self.bytes.len() {
            return Err(RivDecodeError::UnexpectedEof { context });
        }
        let slice = &self.bytes[self.offset..end];
        self.offset = end;
        Ok(slice)
    }
}

fn read_varuint_u64(
    cursor: &mut ByteCursor<'_>,
    context: &'static str,
) -> Result<u64, RivDecodeError> {
    let mut value = 0u64;
    let mut shift = 0u32;

    loop {
        let byte = cursor.read_byte(context)?;
        let payload = u64::from(byte & 0x7f);
        let shifted = payload
            .checked_shl(shift)
            .ok_or(RivDecodeError::VaruintOverflow { context })?;
        value = value
            .checked_add(shifted)
            .ok_or(RivDecodeError::VaruintOverflow { context })?;

        if (byte & 0x80) == 0 {
            return Ok(value);
        }

        shift = shift
            .checked_add(7)
            .ok_or(RivDecodeError::VaruintOverflow { context })?;
        if shift > 63 {
            return Err(RivDecodeError::VaruintOverflow { context });
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        build_minimal_artboard_riv, encode_runtime_header, encode_varuint_u32,
        minimal_artboard_object_records, minimal_property_field_types, HeaderFieldType,
        MinimalArtboardSpec, RuntimeHeaderInput,
    };

    use super::*;

    #[test]
    fn decode_minimal_riv_with_fallback_and_roundtrip_succeeds() {
        let spec = MinimalArtboardSpec::default();
        let bytes = build_minimal_artboard_riv(&spec).expect("minimal riv should encode");
        let fallback = decode_field_types_from_header_field_types(&minimal_property_field_types());

        let decoded = validate_riv_roundtrip(&bytes, &fallback).expect("roundtrip should validate");
        assert_eq!(decoded.header.major_version, 7);
        assert_eq!(decoded.header.minor_version, 0);
        assert_eq!(decoded.header.file_id, 1);
        assert_eq!(decoded.objects.len(), 2);
        assert_eq!(decoded.objects[0].type_key, 23);
        assert_eq!(decoded.objects[1].type_key, 1);
    }

    #[test]
    fn decode_known_registry_properties_without_fallback_succeeds() {
        let spec = MinimalArtboardSpec::default();
        let bytes = build_minimal_artboard_riv(&spec).expect("minimal riv should encode");

        let decoded = decode_riv_file(&bytes, &BTreeMap::new())
            .expect("known registry properties should decode without fallback");
        assert_eq!(decoded.objects.len(), 2);
        assert_eq!(decoded.objects[1].type_key, 1);
    }

    #[test]
    fn decode_unknown_property_without_fallback_fails_for_unknown_property_type() {
        let header = RuntimeHeaderInput {
            major_version: 7,
            minor_version: 0,
            file_id: 1,
            property_field_types: BTreeMap::new(),
        };
        let mut bytes = encode_runtime_header(&header).expect("header should encode");
        encode_varuint_u32(1, &mut bytes);
        encode_varuint_u32(9999, &mut bytes);

        let err = decode_riv_file(&bytes, &BTreeMap::new()).expect_err("unknown property expected");
        assert_eq!(
            err,
            RivDecodeError::UnknownPropertyFieldType {
                object_type_key: 1,
                property_key: 9999,
            }
        );
    }

    #[test]
    fn decode_riv_with_header_field_table_does_not_require_fallback() {
        let spec = MinimalArtboardSpec::default();
        let header = RuntimeHeaderInput {
            major_version: spec.major_version,
            minor_version: spec.minor_version,
            file_id: spec.file_id,
            property_field_types: minimal_property_field_types(),
        };
        let objects = minimal_artboard_object_records(&spec);
        let bytes = encode_riv_file(&header, &objects).expect("riv should encode");

        let decoded =
            validate_riv_roundtrip(&bytes, &BTreeMap::new()).expect("header table should decode");
        assert_eq!(decoded.header.property_field_types.len(), 3);
        assert_eq!(
            decoded.header.property_field_types.get(&4),
            Some(&DecodeFieldType::String)
        );
        assert_eq!(
            decoded.header.property_field_types.get(&7),
            Some(&DecodeFieldType::Double)
        );
        assert_eq!(
            decoded.header.property_field_types.get(&8),
            Some(&DecodeFieldType::Double)
        );
    }

    #[test]
    fn decode_header_field_table_across_multiple_words() {
        let mut property_field_types = BTreeMap::new();
        property_field_types.insert(4, HeaderFieldType::String);
        property_field_types.insert(5, HeaderFieldType::Uint);
        property_field_types.insert(6, HeaderFieldType::Color);
        property_field_types.insert(7, HeaderFieldType::Double);
        property_field_types.insert(8, HeaderFieldType::Uint);
        property_field_types.insert(9, HeaderFieldType::String);

        let header = RuntimeHeaderInput {
            major_version: 7,
            minor_version: 0,
            file_id: 1,
            property_field_types: property_field_types.clone(),
        };
        let bytes = encode_runtime_header(&header).expect("header should encode");

        let decoded =
            decode_riv_file(&bytes, &BTreeMap::new()).expect("header should decode without data");
        assert!(decoded.objects.is_empty());
        assert_eq!(decoded.header.major_version, 7);
        assert_eq!(decoded.header.minor_version, 0);
        assert_eq!(decoded.header.file_id, 1);
        assert_eq!(
            decoded.header.property_field_types,
            decode_field_types_from_header_field_types(&property_field_types)
        );
    }

    #[test]
    fn validate_roundtrip_detects_non_canonical_property_order() {
        let bytes = vec![
            0x52, 0x49, 0x56, 0x45, // RIVE
            0x07, 0x00, 0x01,
            0x00, // header (major, minor, file id, property table terminator)
            0x17, 0x00, // backboard + terminator
            0x01, // artboard
            0x07, 0x00, 0x00, 0xf0, 0x44, // width first (non-canonical order)
            0x04, 0x0b, 0x4d, 0x79, 0x20, 0x41, 0x72, 0x74, 0x62, 0x6f, 0x61, 0x72,
            0x64, // name
            0x08, 0x00, 0x00, 0x87, 0x44, // height
            0x00, // terminator
        ];
        let fallback = decode_field_types_from_header_field_types(&minimal_property_field_types());

        let err = validate_riv_roundtrip(&bytes, &fallback).expect_err("roundtrip should fail");
        assert_eq!(
            err,
            RivDecodeError::RoundtripMismatch {
                original_len: 35,
                reencoded_len: 35,
            }
        );
    }
}
