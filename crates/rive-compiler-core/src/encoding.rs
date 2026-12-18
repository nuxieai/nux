use std::collections::BTreeMap;

use thiserror::Error;

pub const RUNTIME_HEADER_FINGERPRINT: &[u8; 4] = b"RIVE";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderFieldType {
    Uint = 0,
    String = 1,
    Double = 2,
    Color = 3,
}

impl HeaderFieldType {
    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeHeaderInput {
    pub major_version: u32,
    pub minor_version: u32,
    pub file_id: u32,
    pub property_field_types: BTreeMap<u16, HeaderFieldType>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum HeaderEncodeError {
    #[error("invalid property field index {field_index} for property key {property_key}")]
    InvalidFieldIndex { property_key: u16, field_index: u8 },
}

pub fn encode_varuint_u32(value: u32, out: &mut Vec<u8>) {
    encode_varuint_u64(u64::from(value), out);
}

pub fn encode_varuint_u64(mut value: u64, out: &mut Vec<u8>) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

pub fn encode_u32_le(value: u32, out: &mut Vec<u8>) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub fn encode_runtime_header(input: &RuntimeHeaderInput) -> Result<Vec<u8>, HeaderEncodeError> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(RUNTIME_HEADER_FINGERPRINT);

    encode_varuint_u32(input.major_version, &mut bytes);
    encode_varuint_u32(input.minor_version, &mut bytes);
    encode_varuint_u32(input.file_id, &mut bytes);

    for property_key in input.property_field_types.keys() {
        encode_varuint_u32(u32::from(*property_key), &mut bytes);
    }
    encode_varuint_u32(0, &mut bytes);

    // Runtime header decoding in rive-runtime consumes one u32 for every 4
    // property field entries (2 bits each, packed into the low byte).
    let mut current_word: u32 = 0;
    let mut entries_in_word: u8 = 0;

    for (property_key, field_type) in &input.property_field_types {
        let field_index = field_type.as_u8();
        if field_index > 3 {
            return Err(HeaderEncodeError::InvalidFieldIndex {
                property_key: *property_key,
                field_index,
            });
        }

        let bit_index = u32::from(entries_in_word) * 2;
        current_word |= u32::from(field_index) << bit_index;
        entries_in_word += 1;

        if entries_in_word == 4 {
            encode_u32_le(current_word, &mut bytes);
            current_word = 0;
            entries_in_word = 0;
        }
    }

    if entries_in_word > 0 {
        encode_u32_le(current_word, &mut bytes);
    }

    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_varuint_matches_expected_examples() {
        let mut bytes = Vec::new();
        encode_varuint_u64(0, &mut bytes);
        assert_eq!(bytes, vec![0x00]);

        bytes.clear();
        encode_varuint_u64(127, &mut bytes);
        assert_eq!(bytes, vec![0x7f]);

        bytes.clear();
        encode_varuint_u64(128, &mut bytes);
        assert_eq!(bytes, vec![0x80, 0x01]);

        bytes.clear();
        encode_varuint_u64(300, &mut bytes);
        assert_eq!(bytes, vec![0xac, 0x02]);

        bytes.clear();
        encode_varuint_u64(u64::from(u32::MAX), &mut bytes);
        assert_eq!(bytes, vec![0xff, 0xff, 0xff, 0xff, 0x0f]);
    }

    #[test]
    fn encode_runtime_header_without_properties() {
        let input = RuntimeHeaderInput {
            major_version: 7,
            minor_version: 0,
            file_id: 42,
            property_field_types: BTreeMap::new(),
        };

        let encoded = encode_runtime_header(&input).expect("header should encode");
        assert_eq!(encoded, b"RIVE\x07\x00\x2a\x00".to_vec());
    }

    #[test]
    fn encode_runtime_header_packs_property_field_indices() {
        let mut properties = BTreeMap::new();
        properties.insert(4, HeaderFieldType::String);
        properties.insert(5, HeaderFieldType::Uint);
        properties.insert(8, HeaderFieldType::Color);

        let input = RuntimeHeaderInput {
            major_version: 7,
            minor_version: 0,
            file_id: 9,
            property_field_types: properties,
        };

        let encoded = encode_runtime_header(&input).expect("header should encode");
        assert_eq!(
            encoded,
            vec![
                0x52, 0x49, 0x56, 0x45, // RIVE
                0x07, 0x00, 0x09, // major, minor, file_id
                0x04, 0x05, 0x08, 0x00, // property table + terminator
                0x31, 0x00, 0x00, 0x00, // packed 2-bit field indices
            ]
        );
    }

    #[test]
    fn encode_runtime_header_packs_entries_across_multiple_u32_words() {
        let mut properties = BTreeMap::new();
        properties.insert(4, HeaderFieldType::String);
        properties.insert(5, HeaderFieldType::Uint);
        properties.insert(6, HeaderFieldType::Color);
        properties.insert(7, HeaderFieldType::Double);
        properties.insert(8, HeaderFieldType::Uint);
        properties.insert(9, HeaderFieldType::String);

        let input = RuntimeHeaderInput {
            major_version: 7,
            minor_version: 0,
            file_id: 9,
            property_field_types: properties,
        };

        let encoded = encode_runtime_header(&input).expect("header should encode");
        assert_eq!(
            encoded,
            vec![
                0x52, 0x49, 0x56, 0x45, // RIVE
                0x07, 0x00, 0x09, // major, minor, file_id
                0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x00, // property table + terminator
                0xb1, 0x00, 0x00, 0x00, // first 4 entries packed into low byte
                0x04, 0x00, 0x00, 0x00, // remaining 2 entries packed into low byte
            ]
        );
    }
}
