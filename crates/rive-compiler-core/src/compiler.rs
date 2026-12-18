use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    collect_feature_usage, decode_field_types_from_header_field_types,
    encode_riv_file_with_ordering, minimal_property_field_types, validate_riv_roundtrip,
    CompileFeatureUsage, DecodeFieldType, DependencyReason, ObjectDependency,
    OrderableRuntimeObject, RuntimeHeaderInput, RuntimeObjectRecord, RuntimeProperty,
    RuntimePropertyValue, ARTBOARD_TYPE_KEY, BACKBOARD_TYPE_KEY, COMPILER_VERSION,
    COMPONENT_NAME_PROPERTY_KEY, LAYOUT_HEIGHT_PROPERTY_KEY, LAYOUT_WIDTH_PROPERTY_KEY,
};

fn default_major_version() -> u32 {
    7
}

fn default_minor_version() -> u32 {
    0
}

fn default_file_id() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtboardCompileSpec {
    pub id: String,
    pub name: String,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtboardBundleCompileSpec {
    #[serde(default = "default_major_version")]
    pub major_version: u32,
    #[serde(default = "default_minor_version")]
    pub minor_version: u32,
    #[serde(default = "default_file_id")]
    pub file_id: u32,
    pub artboards: Vec<ArtboardCompileSpec>,
}

impl Default for ArtboardBundleCompileSpec {
    fn default() -> Self {
        Self {
            major_version: default_major_version(),
            minor_version: default_minor_version(),
            file_id: default_file_id(),
            artboards: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtboardBundleCompileReport {
    pub major_version: u32,
    pub minor_version: u32,
    pub file_id: u32,
    pub compiler_version: String,
    pub artboard_count: usize,
    pub object_count: usize,
    pub output_size_bytes: usize,
    pub output_sha256: String,
    pub enabled_feature_ids: Vec<String>,
    pub roundtrip_validated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtboardBundleCompileOutput {
    pub riv_bytes: Vec<u8>,
    pub report: ArtboardBundleCompileReport,
}

#[derive(Debug, Error, PartialEq)]
pub enum ArtboardCompileError {
    #[error("spec must include at least one artboard")]
    EmptyArtboards,
    #[error("duplicate artboard id '{id}'")]
    DuplicateArtboardId { id: String },
    #[error("duplicate artboard name '{name}'")]
    DuplicateArtboardName { name: String },
    #[error("artboard '{id}' has invalid {field} value {value}")]
    InvalidArtboardDimension {
        id: String,
        field: &'static str,
        value: f32,
    },
    #[error(transparent)]
    Encode(#[from] crate::RivEncodeError),
    #[error(transparent)]
    Decode(#[from] crate::RivDecodeError),
}

pub fn compile_artboard_bundle(
    spec: &ArtboardBundleCompileSpec,
) -> Result<ArtboardBundleCompileOutput, ArtboardCompileError> {
    compile_artboard_bundle_internal(spec, false)
}

pub fn compile_artboard_bundle_verified(
    spec: &ArtboardBundleCompileSpec,
) -> Result<ArtboardBundleCompileOutput, ArtboardCompileError> {
    compile_artboard_bundle_internal(spec, true)
}

fn compile_artboard_bundle_internal(
    spec: &ArtboardBundleCompileSpec,
    validate_roundtrip: bool,
) -> Result<ArtboardBundleCompileOutput, ArtboardCompileError> {
    validate_artboard_specs(&spec.artboards)?;

    let mut ordered_artboards = spec.artboards.clone();
    ordered_artboards.sort_by(|left, right| left.id.cmp(&right.id));

    let orderable_objects = build_orderable_objects(&ordered_artboards);
    let runtime_objects: Vec<RuntimeObjectRecord> = orderable_objects
        .iter()
        .map(|object| object.record.clone())
        .collect();
    let feature_usage = collect_feature_usage(&runtime_objects);

    let header = RuntimeHeaderInput {
        major_version: spec.major_version,
        minor_version: spec.minor_version,
        file_id: spec.file_id,
        property_field_types: Default::default(),
    };
    let riv_bytes = encode_riv_file_with_ordering(&header, &orderable_objects)?;

    if validate_roundtrip {
        let fallback_property_types: std::collections::BTreeMap<u16, DecodeFieldType> =
            decode_field_types_from_header_field_types(&minimal_property_field_types());
        let _ = validate_riv_roundtrip(&riv_bytes, &fallback_property_types)?;
    }

    let report = build_compile_report(
        spec,
        &feature_usage,
        runtime_objects.len(),
        &riv_bytes,
        validate_roundtrip,
    );
    Ok(ArtboardBundleCompileOutput { riv_bytes, report })
}

fn build_compile_report(
    spec: &ArtboardBundleCompileSpec,
    feature_usage: &CompileFeatureUsage,
    object_count: usize,
    riv_bytes: &[u8],
    roundtrip_validated: bool,
) -> ArtboardBundleCompileReport {
    let output_sha256 = {
        let mut hasher = Sha256::new();
        hasher.update(riv_bytes);
        let digest = hasher.finalize();
        let mut out = String::with_capacity(digest.len() * 2);
        for byte in digest {
            out.push_str(&format!("{byte:02x}"));
        }
        out
    };

    ArtboardBundleCompileReport {
        major_version: spec.major_version,
        minor_version: spec.minor_version,
        file_id: spec.file_id,
        compiler_version: COMPILER_VERSION.to_string(),
        artboard_count: spec.artboards.len(),
        object_count,
        output_size_bytes: riv_bytes.len(),
        output_sha256,
        enabled_feature_ids: feature_usage.enabled_feature_ids(),
        roundtrip_validated,
    }
}

fn validate_artboard_specs(artboards: &[ArtboardCompileSpec]) -> Result<(), ArtboardCompileError> {
    if artboards.is_empty() {
        return Err(ArtboardCompileError::EmptyArtboards);
    }

    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    for artboard in artboards {
        if !ids.insert(artboard.id.clone()) {
            return Err(ArtboardCompileError::DuplicateArtboardId {
                id: artboard.id.clone(),
            });
        }
        if !names.insert(artboard.name.clone()) {
            return Err(ArtboardCompileError::DuplicateArtboardName {
                name: artboard.name.clone(),
            });
        }

        for (field, value) in [("width", artboard.width), ("height", artboard.height)] {
            if !value.is_finite() || value <= 0.0 {
                return Err(ArtboardCompileError::InvalidArtboardDimension {
                    id: artboard.id.clone(),
                    field,
                    value,
                });
            }
        }
    }

    Ok(())
}

fn build_orderable_objects(artboards: &[ArtboardCompileSpec]) -> Vec<OrderableRuntimeObject> {
    let mut objects = Vec::with_capacity(artboards.len() + 1);

    objects.push(OrderableRuntimeObject {
        object_key: "backboard".to_string(),
        stable_sort_key: "000_backboard".to_string(),
        record: RuntimeObjectRecord {
            type_key: BACKBOARD_TYPE_KEY,
            properties: vec![],
        },
        dependencies: vec![],
    });

    for (index, artboard) in artboards.iter().enumerate() {
        objects.push(OrderableRuntimeObject {
            object_key: format!("artboard/{}", artboard.id),
            stable_sort_key: format!("100_artboard_{index:04}_{}", artboard.id),
            record: RuntimeObjectRecord {
                type_key: ARTBOARD_TYPE_KEY,
                properties: vec![
                    RuntimeProperty {
                        key: COMPONENT_NAME_PROPERTY_KEY,
                        value: RuntimePropertyValue::String(artboard.name.clone()),
                    },
                    RuntimeProperty {
                        key: LAYOUT_WIDTH_PROPERTY_KEY,
                        value: RuntimePropertyValue::Double(artboard.width),
                    },
                    RuntimeProperty {
                        key: LAYOUT_HEIGHT_PROPERTY_KEY,
                        value: RuntimePropertyValue::Double(artboard.height),
                    },
                ],
            },
            dependencies: vec![ObjectDependency {
                target_key: "backboard".to_string(),
                reason: DependencyReason::ParentChild,
            }],
        });
    }

    objects
}

#[cfg(test)]
mod tests {
    use crate::{build_minimal_artboard_riv, MinimalArtboardSpec};

    use super::*;

    fn default_spec() -> ArtboardBundleCompileSpec {
        ArtboardBundleCompileSpec {
            artboards: vec![ArtboardCompileSpec {
                id: "artboard_main".to_string(),
                name: "My Artboard".to_string(),
                width: 1920.0,
                height: 1080.0,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn compile_single_artboard_matches_minimal_builder() {
        let expected = build_minimal_artboard_riv(&MinimalArtboardSpec::default())
            .expect("minimal builder should encode");
        let output = compile_artboard_bundle(&default_spec()).expect("compile should succeed");

        assert_eq!(output.riv_bytes, expected);
        assert_eq!(output.report.artboard_count, 1);
        assert_eq!(output.report.object_count, 2);
        assert!(!output.report.roundtrip_validated);
    }

    #[test]
    fn compile_is_deterministic_regardless_of_input_order() {
        let mut spec_a = default_spec();
        spec_a.artboards.push(ArtboardCompileSpec {
            id: "artboard_secondary".to_string(),
            name: "Secondary".to_string(),
            width: 800.0,
            height: 600.0,
        });

        let mut spec_b = spec_a.clone();
        spec_b.artboards.reverse();

        let output_a = compile_artboard_bundle(&spec_a).expect("compile a should succeed");
        let output_b = compile_artboard_bundle(&spec_b).expect("compile b should succeed");

        assert_eq!(output_a.riv_bytes, output_b.riv_bytes);
        assert_eq!(output_a.report.output_sha256, output_b.report.output_sha256);
    }

    #[test]
    fn compile_rejects_empty_artboards() {
        let err = compile_artboard_bundle(&ArtboardBundleCompileSpec::default())
            .expect_err("empty artboards should fail");
        assert_eq!(err, ArtboardCompileError::EmptyArtboards);
    }

    #[test]
    fn compile_rejects_duplicate_artboard_ids() {
        let mut spec = default_spec();
        spec.artboards.push(ArtboardCompileSpec {
            id: "artboard_main".to_string(),
            name: "Different Name".to_string(),
            width: 100.0,
            height: 100.0,
        });

        let err = compile_artboard_bundle(&spec).expect_err("duplicate ids should fail");
        assert_eq!(
            err,
            ArtboardCompileError::DuplicateArtboardId {
                id: "artboard_main".to_string()
            }
        );
    }

    #[test]
    fn compile_rejects_duplicate_artboard_names() {
        let mut spec = default_spec();
        spec.artboards.push(ArtboardCompileSpec {
            id: "artboard_secondary".to_string(),
            name: "My Artboard".to_string(),
            width: 100.0,
            height: 100.0,
        });

        let err = compile_artboard_bundle(&spec).expect_err("duplicate names should fail");
        assert_eq!(
            err,
            ArtboardCompileError::DuplicateArtboardName {
                name: "My Artboard".to_string()
            }
        );
    }

    #[test]
    fn compile_rejects_invalid_dimensions() {
        let mut spec = default_spec();
        spec.artboards[0].width = 0.0;

        let err = compile_artboard_bundle(&spec).expect_err("invalid width should fail");
        assert_eq!(
            err,
            ArtboardCompileError::InvalidArtboardDimension {
                id: "artboard_main".to_string(),
                field: "width",
                value: 0.0,
            }
        );
    }

    #[test]
    fn compile_verified_sets_roundtrip_flag() {
        let output = compile_artboard_bundle_verified(&default_spec())
            .expect("verified compile should pass");
        assert!(output.report.roundtrip_validated);
    }
}
