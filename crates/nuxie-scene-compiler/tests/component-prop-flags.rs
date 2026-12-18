use nuxie_scene_compiler::SceneComponentPropDeclaration;
use serde_json::json;

#[test]
fn output_and_required_flags_survive_native_declaration_reading() {
    let declaration: SceneComponentPropDeclaration = serde_json::from_value(json!({
        "type":"number", "defaultValue":3, "output":true, "required":true
    })).unwrap();
    assert!(declaration.writable);
    let encoded = serde_json::to_value(&declaration).unwrap();
    assert_eq!(encoded["output"], true);
    assert_eq!(encoded["required"], true);
    assert!(encoded.get("writable").is_none());
    assert!(serde_json::from_value::<SceneComponentPropDeclaration>(json!({
        "type":"number", "writable":true
    })).is_err());
}

#[test]
fn multiple_enum_declarations_keep_array_starting_picks() {
    let written = json!({"type":"enum","values":["sleep","focus"],"multiple":true,
        "defaultValue":["focus"],"output":true});
    let declaration: SceneComponentPropDeclaration = serde_json::from_value(written).unwrap();
    let encoded = serde_json::to_value(declaration).unwrap();
    assert_eq!(encoded["multiple"], true);
    assert_eq!(encoded["defaultValue"], json!(["focus"]));
    assert_eq!(encoded["values"], json!(["sleep","focus"]));
}
