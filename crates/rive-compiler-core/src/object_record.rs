use std::collections::BTreeSet;

use thiserror::Error;

use crate::{encode_u32_le, encode_varuint_u32};

#[derive(Debug, Clone, PartialEq)]
pub enum RuntimePropertyValue {
    Uint(u32),
    String(String),
    Double(f32),
    Color(u32),
    Bool(bool),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeProperty {
    pub key: u16,
    pub value: RuntimePropertyValue,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeObjectRecord {
    pub type_key: u16,
    pub properties: Vec<RuntimeProperty>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ObjectEncodeError {
    #[error("duplicate property key {property_key} on type key {type_key}")]
    DuplicatePropertyKey { type_key: u16, property_key: u16 },
}

/// Applies the encoder's canonical ordering (each object's properties sorted
/// by key) without encoding. `encode → decode` returns records in this form,
/// so record-level fixpoint comparisons must canonicalize both sides with
/// THIS function — if the encoder's ordering rule ever changes, the
/// comparison rule changes with it.
pub fn canonicalize_runtime_object_records(records: &mut [RuntimeObjectRecord]) {
    for record in records {
        record.properties.sort_by_key(|property| property.key);
    }
}

pub fn encode_runtime_object_record(
    object: &RuntimeObjectRecord,
) -> Result<Vec<u8>, ObjectEncodeError> {
    let mut bytes = Vec::new();
    encode_varuint_u32(u32::from(object.type_key), &mut bytes);

    let mut properties = object.properties.clone();
    properties.sort_by_key(|property| property.key);

    let mut seen = BTreeSet::new();
    for property in properties {
        if !seen.insert(property.key) {
            return Err(ObjectEncodeError::DuplicatePropertyKey {
                type_key: object.type_key,
                property_key: property.key,
            });
        }

        encode_varuint_u32(u32::from(property.key), &mut bytes);
        encode_property_value(&property.value, &mut bytes);
    }

    encode_varuint_u32(0, &mut bytes);
    Ok(bytes)
}

pub fn encode_runtime_object_records(
    objects: &[RuntimeObjectRecord],
) -> Result<Vec<u8>, ObjectEncodeError> {
    let mut bytes = Vec::new();
    for object in objects {
        let encoded = encode_runtime_object_record(object)?;
        bytes.extend(encoded);
    }
    Ok(bytes)
}

fn encode_property_value(value: &RuntimePropertyValue, out: &mut Vec<u8>) {
    match value {
        RuntimePropertyValue::Uint(value) => encode_varuint_u32(*value, out),
        RuntimePropertyValue::String(value) => {
            encode_varuint_u32(value.len() as u32, out);
            out.extend_from_slice(value.as_bytes());
        }
        RuntimePropertyValue::Double(value) => out.extend_from_slice(&value.to_le_bytes()),
        RuntimePropertyValue::Color(value) => encode_u32_le(*value, out),
        RuntimePropertyValue::Bool(value) => out.push(if *value { 1 } else { 0 }),
        RuntimePropertyValue::Bytes(value) => {
            encode_varuint_u32(value.len() as u32, out);
            out.extend_from_slice(value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_runtime_object_record_sorts_properties_and_appends_terminator() {
        let object = RuntimeObjectRecord {
            type_key: 23,
            properties: vec![
                RuntimeProperty {
                    key: 5,
                    value: RuntimePropertyValue::Uint(1),
                },
                RuntimeProperty {
                    key: 4,
                    value: RuntimePropertyValue::String("a".to_string()),
                },
            ],
        };

        let encoded = encode_runtime_object_record(&object).expect("object should encode");
        assert_eq!(encoded, vec![0x17, 0x04, 0x01, 0x61, 0x05, 0x01, 0x00]);
    }

    #[test]
    fn encode_runtime_object_record_supports_core_field_encodings() {
        let object = RuntimeObjectRecord {
            type_key: 42,
            properties: vec![
                RuntimeProperty {
                    key: 1,
                    value: RuntimePropertyValue::Bool(true),
                },
                RuntimeProperty {
                    key: 2,
                    value: RuntimePropertyValue::Color(0x11223344),
                },
                RuntimeProperty {
                    key: 3,
                    value: RuntimePropertyValue::Double(1.5),
                },
                RuntimeProperty {
                    key: 4,
                    value: RuntimePropertyValue::Bytes(vec![0x01, 0x02, 0x03]),
                },
            ],
        };

        let encoded = encode_runtime_object_record(&object).expect("object should encode");
        assert_eq!(
            encoded,
            vec![
                0x2a, // type key
                0x01, 0x01, // key=1, bool=true
                0x02, 0x44, 0x33, 0x22, 0x11, // key=2, color u32-le
                0x03, 0x00, 0x00, 0xc0, 0x3f, // key=3, f32-le (1.5)
                0x04, 0x03, 0x01, 0x02, 0x03, // key=4, bytes len + bytes
                0x00, // terminator
            ]
        );
    }

    #[test]
    fn encode_runtime_object_record_rejects_duplicate_property_keys() {
        let object = RuntimeObjectRecord {
            type_key: 10,
            properties: vec![
                RuntimeProperty {
                    key: 4,
                    value: RuntimePropertyValue::String("a".to_string()),
                },
                RuntimeProperty {
                    key: 4,
                    value: RuntimePropertyValue::String("b".to_string()),
                },
            ],
        };

        let err = encode_runtime_object_record(&object).expect_err("should reject duplicates");
        assert_eq!(
            err,
            ObjectEncodeError::DuplicatePropertyKey {
                type_key: 10,
                property_key: 4
            }
        );
    }
}
