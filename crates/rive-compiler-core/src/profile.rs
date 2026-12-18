use std::collections::BTreeSet;

use crate::RuntimeObjectRecord;

pub const COMPILER_VERSION: &str = "2026-05-15";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CompileFeatureUsage {
    pub type_keys: BTreeSet<u16>,
    pub property_keys: BTreeSet<u16>,
}

impl CompileFeatureUsage {
    pub fn enabled_feature_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for key in &self.type_keys {
            ids.push(format!("rive.type_key.{key}"));
        }
        for key in &self.property_keys {
            ids.push(format!("rive.property_key.{key}"));
        }
        ids
    }
}

pub fn collect_feature_usage(objects: &[RuntimeObjectRecord]) -> CompileFeatureUsage {
    let mut type_keys = BTreeSet::new();
    let mut property_keys = BTreeSet::new();

    for object in objects {
        type_keys.insert(object.type_key);
        for property in &object.properties {
            property_keys.insert(property.key);
        }
    }

    CompileFeatureUsage {
        type_keys,
        property_keys,
    }
}

#[cfg(test)]
mod tests {
    use crate::{RuntimeProperty, RuntimePropertyValue};

    use super::*;

    #[test]
    fn collect_feature_usage_tracks_unique_type_and_property_keys() {
        let usage = collect_feature_usage(&[
            RuntimeObjectRecord {
                type_key: 23,
                properties: vec![
                    RuntimeProperty {
                        key: 4,
                        value: RuntimePropertyValue::String("a".to_string()),
                    },
                    RuntimeProperty {
                        key: 7,
                        value: RuntimePropertyValue::Double(1.0),
                    },
                ],
            },
            RuntimeObjectRecord {
                type_key: 1,
                properties: vec![
                    RuntimeProperty {
                        key: 7,
                        value: RuntimePropertyValue::Double(2.0),
                    },
                    RuntimeProperty {
                        key: 8,
                        value: RuntimePropertyValue::Double(3.0),
                    },
                ],
            },
        ]);

        assert_eq!(usage.type_keys.into_iter().collect::<Vec<_>>(), vec![1, 23]);
        assert_eq!(
            usage.property_keys.into_iter().collect::<Vec<_>>(),
            vec![4, 7, 8]
        );
    }

    #[test]
    fn enabled_feature_ids_are_sorted_and_stable() {
        let usage = CompileFeatureUsage {
            type_keys: [23, 1].into_iter().collect(),
            property_keys: [8, 4].into_iter().collect(),
        };

        assert_eq!(
            usage.enabled_feature_ids(),
            vec![
                "rive.type_key.1".to_string(),
                "rive.type_key.23".to_string(),
                "rive.property_key.4".to_string(),
                "rive.property_key.8".to_string(),
            ]
        );
    }
}
