use nuxie_scene_compiler::document_lowering::{
    lower_document, DesignSystemSource, DocumentEnvironment, DocumentRow, DocumentSource,
};
use nuxie_scene_compiler::SceneViewVisibilityCondition;
use serde_json::json;

#[test]
fn nested_layout_and_visibility_conditionals_materialize_one_typed_root() {
    let root = json!({});
    let screen = json!({ "canvas": { "dimensions": { "width": 320, "height": 640 } } });
    let tree = json!({});
    let projection = json!({
        "kind": "view",
        "viewKind": "content",
        "view": {
            "type": "Projection",
            "kind": "Conditional",
            "structuralMode": "layout",
            "test": {
                "kind": "Path", "root": "vm",
                "segments": [{ "type": "prop", "name": "selected" }],
                "pathRef": { "kind": "ids", "pathIds": [101, 8] }
            },
            "consequent": {
                "kind": "Nodes",
                "nodes": [{
                    "id": "trial-conditional",
                    "type": "Projection",
                    "kind": "Conditional",
                    "structuralMode": "visibility",
                    "test": {
                        "kind": "Path", "root": "vm",
                        "segments": [{ "type": "prop", "name": "hasTrial" }],
                        "pathRef": { "kind": "ids", "pathIds": [101, 7] }
                    },
                    "consequent": {
                        "kind": "Nodes",
                        "nodes": [{
                            "id": "trial-copy",
                            "type": "View",
                            "systemId": "Text",
                            "text": "Start free trial",
                            "props": { "style": { "width": 120, "height": 24 } }
                        }]
                    }
                }]
            }
        }
    });
    let source = DocumentSource {
        project_data: None,
        design_system: DesignSystemSource::default(),
        rows: vec![
            DocumentRow {
                id: "root",
                parent_id: None,
                order_key: None,
                kind: Some("root"),
                node_type: None,
                name: None,
                data: &root,
            },
            DocumentRow {
                id: "screen",
                parent_id: Some("root"),
                order_key: Some("a0"),
                kind: Some("artboard"),
                node_type: None,
                name: None,
                data: &screen,
            },
            DocumentRow {
                id: "tree",
                parent_id: Some("screen"),
                order_key: None,
                kind: Some("view_tree"),
                node_type: None,
                name: None,
                data: &tree,
            },
            DocumentRow {
                id: "projection",
                parent_id: Some("tree"),
                order_key: None,
                kind: Some("view"),
                node_type: None,
                name: None,
                data: &projection,
            },
        ],
    };

    let lowered = lower_document(&source, &DocumentEnvironment::default());

    assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
    let copy = lowered
        .scene_views
        .iter()
        .find(|view| view.node_id == "trial-copy")
        .expect("nested conditional branch materializes");
    assert_eq!(copy.component_type.as_deref(), Some("Text"));
    assert_eq!(
        copy.visibility_binding
            .as_ref()
            .map(|binding| (binding.property_id, binding.condition)),
        Some((7, SceneViewVisibilityCondition::WhenTrue))
    );
    assert_eq!(
        copy.layout_visibility_binding.as_ref().map(|binding| (
            binding.property_id,
            binding.condition,
            binding.collapse_layout
        )),
        Some((8, SceneViewVisibilityCondition::WhenTrue, true))
    );
}
