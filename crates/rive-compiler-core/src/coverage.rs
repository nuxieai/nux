use serde::{Deserialize, Serialize};

use crate::{
    all_property_registry_entries, all_type_registry_entries, CoreFieldType, COMPILER_VERSION,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageSummary {
    pub total_type_keys: usize,
    pub total_property_keys: usize,
    pub core_supported_property_keys: usize,
    pub unsupported_property_keys: usize,
    pub header_compatible_property_keys: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeCoverageEntry {
    pub key: u16,
    pub symbol: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PropertyCoverageEntry {
    pub key: u16,
    pub symbol: String,
    pub field_type: Option<CoreFieldType>,
    pub header_compatible: bool,
    pub core_supported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageReport {
    pub compiler_version: String,
    pub summary: CoverageSummary,
    pub type_keys: Vec<TypeCoverageEntry>,
    pub property_keys: Vec<PropertyCoverageEntry>,
}

pub fn build_coverage_report() -> CoverageReport {
    let mut type_keys: Vec<TypeCoverageEntry> = all_type_registry_entries()
        .into_iter()
        .map(|entry| TypeCoverageEntry {
            key: entry.key,
            symbol: entry.symbol,
        })
        .collect();
    type_keys.sort_by_key(|entry| entry.key);

    let mut property_keys: Vec<PropertyCoverageEntry> = all_property_registry_entries()
        .into_iter()
        .map(|entry| {
            let core_supported = entry.field_type.is_some();
            PropertyCoverageEntry {
                key: entry.key,
                symbol: entry.symbol,
                field_type: entry.field_type,
                header_compatible: entry.header_compatible,
                core_supported,
            }
        })
        .collect();
    property_keys.sort_by_key(|entry| entry.key);

    let summary = CoverageSummary {
        total_type_keys: type_keys.len(),
        total_property_keys: property_keys.len(),
        core_supported_property_keys: property_keys
            .iter()
            .filter(|entry| entry.core_supported)
            .count(),
        unsupported_property_keys: property_keys
            .iter()
            .filter(|entry| !entry.core_supported)
            .count(),
        header_compatible_property_keys: property_keys
            .iter()
            .filter(|entry| entry.core_supported && entry.header_compatible)
            .count(),
    };

    CoverageReport {
        compiler_version: COMPILER_VERSION.to_string(),
        summary,
        type_keys,
        property_keys,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_report_is_sorted_and_self_consistent() {
        let report = build_coverage_report();

        let mut sorted_type_keys: Vec<u16> =
            report.type_keys.iter().map(|entry| entry.key).collect();
        sorted_type_keys.sort();
        assert_eq!(
            report
                .type_keys
                .iter()
                .map(|entry| entry.key)
                .collect::<Vec<_>>(),
            sorted_type_keys
        );

        let mut sorted_property_keys: Vec<u16> =
            report.property_keys.iter().map(|entry| entry.key).collect();
        sorted_property_keys.sort();
        assert_eq!(
            report
                .property_keys
                .iter()
                .map(|entry| entry.key)
                .collect::<Vec<_>>(),
            sorted_property_keys
        );

        assert_eq!(
            report.summary.total_type_keys,
            report.type_keys.iter().count()
        );
        assert_eq!(
            report.summary.total_property_keys,
            report.property_keys.iter().count()
        );
        assert_eq!(
            report.summary.core_supported_property_keys + report.summary.unsupported_property_keys,
            report.summary.total_property_keys
        );
    }

    #[test]
    fn minimal_artboard_keys_are_present() {
        let report = build_coverage_report();

        assert!(report.type_keys.iter().any(|entry| entry.key == 1));
        assert!(report.type_keys.iter().any(|entry| entry.key == 23));

        for property_key in [4u16, 7u16, 8u16] {
            assert!(report
                .property_keys
                .iter()
                .any(|entry| entry.key == property_key && entry.core_supported));
        }
    }

    #[test]
    fn unsupported_property_keys_are_marked() {
        let report = build_coverage_report();
        let unsupported = report
            .property_keys
            .iter()
            .filter(|entry| !entry.core_supported)
            .collect::<Vec<_>>();

        for entry in unsupported {
            assert_eq!(entry.field_type, None);
        }
    }
}
