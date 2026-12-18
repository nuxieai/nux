use nuxie_scene_compiler::asset_plan::build_rive_scene_asset_plan;
use nuxie_scene_compiler::document_lowering::{
    lower_document, DocumentEnvironment, DocumentLowering, DocumentRow, DocumentSource,
};
use nuxie_scene_compiler::ScenePicture;
use serde_json::{json, Value};

fn lower_image(source: Value, native_keys: Value, placement: Option<Value>) -> DocumentLowering {
    let mut props = json!({ "source": source, "style": { "width": 24, "height": 24 } });
    props
        .as_object_mut()
        .unwrap()
        .extend(native_keys.as_object().unwrap().clone());
    let data = [
        json!({ "kind": "root" }),
        json!({ "kind": "artboard", "canvas": { "dimensions": { "width": 200, "height": 100 } } }),
        json!({ "kind": "view_tree" }),
        json!({ "kind": "view", "viewKind": "content", "view": {
            "type": "View", "systemId": "Image",
            "props": props
        }}),
    ];
    let rows = [
        ("root", None, "root"),
        ("screen", Some("root"), "artboard"),
        ("tree", Some("screen"), "view_tree"),
        ("photo", Some("tree"), "view"),
    ];
    let mut source = DocumentSource {
        project_data: None,
        design_system: Default::default(),
        rows: rows
            .iter()
            .zip(data.iter())
            .map(|((id, parent_id, kind), data)| DocumentRow {
                id,
                parent_id: *parent_id,
                kind: Some(kind),
                node_type: Some(kind),
                order_key: None,
                name: None,
                data,
            })
            .collect(),
    };
    if let Some(data) = placement.as_ref() {
        source.rows.push(DocumentRow {
            id: "placement",
            parent_id: Some("root"),
            kind: Some("image"),
            node_type: Some("image"),
            order_key: None,
            name: None,
            data,
        });
    }
    lower_document(&source, &DocumentEnvironment::default())
}

#[test]
fn workspace_image_source_resolves_without_a_project_image_or_native_keys() {
    let lowered = lower_image(json!("asset:asset_6bcb59d857050fa9a568e15773"), json!({}), None);
    assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
    let plan = build_rive_scene_asset_plan(&lowered.scene_views);
    assert_eq!(plan.images.len(), 1);
    assert_eq!(
        plan.images[0].resource_asset_key,
        "asset_6bcb59d857050fa9a568e15773"
    );
    assert_eq!(
        plan.images[0].source_asset_key,
        "asset:asset_6bcb59d857050fa9a568e15773"
    );
}

#[test]
fn canvas_placement_does_not_override_workspace_image_source() {
    for status in ["ready", "pending"] {
        let lowered = lower_image(
            json!("asset:photo"),
            json!({}),
            Some(json!({
                "kind": "image", "image": { "status": status, "assetId": "photo",
                    "url": "https://example.test/outdated.png", "intrinsicWidth": 24, "intrinsicHeight": 24 }
            })),
        );
        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let image = lowered
            .scene_views
            .iter()
            .find(|image| image.node_id == "photo")
            .unwrap();
        assert_eq!(image.picture, Some(ScenePicture::Workspace("photo".into())));
    }
}

// A view names its picture once, by `source`. Other keys beside it are not
// names: they cannot disagree with it, whatever they hold.
#[test]
fn only_source_names_a_views_picture() {
    for extras in [
        json!({"imageAssetKey": "forest"}),
        json!({"sourceImageAssetKey": "asset:forest"}),
        json!({"imageAssetKey": "forest", "sourceImageAssetKey": "https://example.test/forest.png"}),
        json!({"imageAssetKey": 42, "sourceImageAssetKey": "   "}),
    ] {
        let lowered = lower_image(json!("asset:lake"), extras, None);
        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let plan = build_rive_scene_asset_plan(&lowered.scene_views);
        assert_eq!(plan.images.len(), 1);
        assert_eq!(plan.images[0].resource_asset_key, "lake");
        assert_eq!(plan.images[0].source_asset_key, "asset:lake");
    }
}

// A source the compiler cannot read is that one view's problem: a warning on
// it, no picture planned for it, and the scene goes on.
#[test]
fn an_unreadable_source_is_a_warning_on_its_view() {
    for source in [
        json!("asset:../photo"),
        json!("nuxie://assets/photo"),
        json!({"uri": "nuxie://assets/photo"}),
        json!("file:///tmp/photo.png"),
        json!(42),
    ] {
        let lowered = lower_image(source.clone(), json!({}), None);
        assert_eq!(lowered.diagnostics.len(), 1, "{source}: {:?}", lowered.diagnostics);
        let warning = &lowered.diagnostics[0];
        assert_eq!(warning.severity, "warning", "{source}");
        assert_eq!(warning.code, "projection.image.source_invalid", "{source}");
        assert_eq!(warning.target.as_deref(), Some("photo"), "{source}");
        assert!(lowered.scene_views.iter().any(|view| view.node_id == "photo"), "{source}");
        assert!(build_rive_scene_asset_plan(&lowered.scene_views).images.is_empty(), "{source}");
    }
}
