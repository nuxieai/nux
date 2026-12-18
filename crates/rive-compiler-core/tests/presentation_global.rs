use rive_compiler_core::{
    HeaderFieldType, RuntimeHeaderInput, RuntimeObjectRecord, RuntimeProperty,
    RuntimePropertyValue, derive_decode_fallback_property_field_types,
    derive_header_property_field_types, encode_riv_file, validate_riv_roundtrip,
};

#[test]
fn global_view_model_type_survives_publication_roundtrip_validation() {
    // Rive's ViewModel viewModelType is Uint key 981; Global is the literal value 2.
    // The historical compiler registry predates that field, so use the same
    // header/fallback derivation and validation as the production publisher.
    let records = vec![RuntimeObjectRecord {
        type_key: 435,
        properties: vec![RuntimeProperty {
            key: 981,
            value: RuntimePropertyValue::Uint(2),
        }],
    }];
    assert!(rive_compiler_core::is_property_key_allowed_for_type(
        435, 981
    ));
    let header = RuntimeHeaderInput {
        major_version: 7,
        minor_version: 0,
        file_id: 1,
        property_field_types: derive_header_property_field_types(&records),
    };
    let bytes = encode_riv_file(&header, &records).unwrap();
    let fallback = derive_decode_fallback_property_field_types(&records);
    validate_riv_roundtrip(&bytes, &fallback).unwrap();
    assert_eq!(
        header.property_field_types.get(&981),
        Some(&HeaderFieldType::Uint)
    );
}
