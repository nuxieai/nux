use thiserror::Error;

use crate::{
    encode_runtime_header, encode_runtime_object_records, order_runtime_objects, HeaderEncodeError,
    ObjectOrderingError, OrderableRuntimeObject, RuntimeHeaderInput, RuntimeObjectRecord,
};

/// The scene format Nuxie declares in the .riv files it hands out: published
/// scenes and the SVG compiler's icons. Phones read 7.3: the iOS SDK's
/// embedded runtime is at 7.3 and its release verifier refuses a newer minor.
/// This moves with the SDK runtime bump, once both SDKs carry a 7.4 runtime.
pub const PUBLISHED_SCENE_FORMAT_MAJOR: u32 = 7;
pub const PUBLISHED_SCENE_FORMAT_MINOR: u32 = 3;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RivEncodeError {
    #[error(transparent)]
    Header(#[from] HeaderEncodeError),
    #[error(transparent)]
    Object(#[from] crate::ObjectEncodeError),
    #[error(transparent)]
    Ordering(#[from] ObjectOrderingError),
}

pub fn encode_riv_file(
    header: &RuntimeHeaderInput,
    objects: &[RuntimeObjectRecord],
) -> Result<Vec<u8>, RivEncodeError> {
    let mut bytes = encode_runtime_header(header)?;
    let object_bytes = encode_runtime_object_records(objects)?;
    bytes.extend(object_bytes);
    Ok(bytes)
}

pub fn encode_riv_file_with_ordering(
    header: &RuntimeHeaderInput,
    orderable_objects: &[OrderableRuntimeObject],
) -> Result<Vec<u8>, RivEncodeError> {
    let sorted = order_runtime_objects(orderable_objects)?;
    let objects: Vec<RuntimeObjectRecord> = sorted.into_iter().map(|item| item.record).collect();
    encode_riv_file(header, &objects)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::{DependencyReason, ObjectDependency, RuntimeProperty, RuntimePropertyValue};

    use super::*;

    #[test]
    fn encode_riv_file_appends_objects_after_header() {
        let header = RuntimeHeaderInput {
            major_version: 7,
            minor_version: 0,
            file_id: 1,
            property_field_types: BTreeMap::new(),
        };

        let objects = vec![RuntimeObjectRecord {
            type_key: 23,
            properties: vec![RuntimeProperty {
                key: 4,
                value: RuntimePropertyValue::String("x".to_string()),
            }],
        }];

        let encoded = encode_riv_file(&header, &objects).expect("file should encode");

        assert_eq!(
            encoded,
            vec![
                0x52, 0x49, 0x56, 0x45, // RIVE
                0x07, 0x00, 0x01, // major, minor, file_id
                0x00, // property terminator
                0x17, // object type key
                0x04, 0x01, 0x78, // property key + string len + bytes
                0x00, // object property terminator
            ]
        );
    }

    #[test]
    fn encode_riv_file_with_ordering_sorts_by_dependencies_before_encoding() {
        let header = RuntimeHeaderInput {
            major_version: 7,
            minor_version: 0,
            file_id: 1,
            property_field_types: BTreeMap::new(),
        };

        let parent = OrderableRuntimeObject {
            object_key: "backboard".to_string(),
            stable_sort_key: "000_backboard".to_string(),
            record: RuntimeObjectRecord {
                type_key: 23,
                properties: vec![],
            },
            dependencies: vec![],
        };

        let child = OrderableRuntimeObject {
            object_key: "artboard".to_string(),
            stable_sort_key: "001_artboard".to_string(),
            record: RuntimeObjectRecord {
                type_key: 1,
                properties: vec![RuntimeProperty {
                    key: 4,
                    value: RuntimePropertyValue::String("x".to_string()),
                }],
            },
            dependencies: vec![ObjectDependency {
                target_key: "backboard".to_string(),
                reason: DependencyReason::ParentChild,
            }],
        };

        let encoded =
            encode_riv_file_with_ordering(&header, &[child, parent]).expect("file should encode");

        assert_eq!(
            encoded,
            vec![
                0x52, 0x49, 0x56, 0x45, // RIVE
                0x07, 0x00, 0x01, // major, minor, file_id
                0x00, // property terminator
                0x17, 0x00, // backboard first
                0x01, // artboard
                0x04, 0x01, 0x78, // property key + string len + bytes
                0x00, // object property terminator
            ]
        );
    }
}
