use std::fs;
use std::path::Path;
use std::process::Command;

fn emit(name: &str, font: &Path, out: &Path) {
    let status = Command::new(env!("CARGO_BIN_EXE_nux-codegen"))
        .args(["fixture", "--name", name, "--font"])
        .arg(font)
        .arg("--out")
        .arg(out)
        .status()
        .expect("run nux-codegen fixture emitter");
    assert!(status.success());
}

fn emit_without_font(name: &str, out: &Path) {
    let status = Command::new(env!("CARGO_BIN_EXE_nux-codegen"))
        .args(["fixture", "--name", name, "--out"])
        .arg(out)
        .status()
        .expect("run nux-codegen fixture emitter");
    assert!(status.success());
}

#[test]
fn fl_e8_fixtures_are_reproducible_importable_and_schema_typed() {
    let root = std::env::temp_dir().join(format!("nuxie-fl-e8-fixtures-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let font = root.join("font.bin");
    fs::write(&font, b"deterministic fixture font payload").unwrap();

    for (name, file_name, type_key) in [
        ("text-style-feature", "text_style_feature.riv", 164),
        (
            "text-variation-modifier",
            "text_variation_modifier.riv",
            162,
        ),
    ] {
        let first = root.join(file_name);
        let second = root.join(format!("second-{file_name}"));
        emit(name, &font, &first);
        emit(name, &font, &second);
        let first_bytes = fs::read(&first).unwrap();
        assert_eq!(first_bytes, fs::read(&second).unwrap());
        let runtime = nux_binary::read_runtime_file(&first_bytes).unwrap();
        assert!(
            runtime
                .objects
                .iter()
                .filter_map(Option::as_ref)
                .any(|object| object.type_key == type_key)
        );
    }

    let first = root.join("transform_live_write.riv");
    let second = root.join("second-transform_live_write.riv");
    emit_without_font("transform-live-write", &first);
    emit_without_font("transform-live-write", &second);
    let first_bytes = fs::read(&first).unwrap();
    assert_eq!(first_bytes, fs::read(&second).unwrap());
    let runtime = nux_binary::read_runtime_file(&first_bytes).unwrap();
    assert!(
        runtime
            .objects
            .iter()
            .filter_map(Option::as_ref)
            .any(|object| object.type_key == 409)
    );

    let first = root.join("grid_justify_items_bind.riv");
    let second = root.join("second-grid_justify_items_bind.riv");
    emit_without_font("grid-justify-items-bind", &first);
    emit_without_font("grid-justify-items-bind", &second);
    let first_bytes = fs::read(&first).unwrap();
    assert_eq!(first_bytes, fs::read(&second).unwrap());
    assert_eq!(
        first_bytes,
        fs::read(
            Path::new(
                option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR"))
            )
            .join("../../fixtures/layout-dirt/grid_justify_items_bind.riv")
        )
        .unwrap(),
        "the checked-in layout-dirt fixture must be regenerated through nux-codegen",
    );
    let runtime = nux_binary::read_runtime_file(&first_bytes).unwrap();
    for type_key in [1058, 447] {
        assert!(
            runtime
                .objects
                .iter()
                .filter_map(Option::as_ref)
                .any(|object| object.type_key == type_key),
            "grid-justify-items-bind fixture must keep type key {type_key}",
        );
    }

    let first = root.join("parent_child_opacity.riv");
    let second = root.join("second-parent_child_opacity.riv");
    emit_without_font("parent-child-opacity", &first);
    emit_without_font("parent-child-opacity", &second);
    let first_bytes = fs::read(&first).unwrap();
    assert_eq!(first_bytes, fs::read(&second).unwrap());
    assert_eq!(
        first_bytes,
        fs::read(
            Path::new(
                option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR"))
            )
            .join("../../fixtures/univ-1278/parent_child_opacity.riv")
        )
        .unwrap(),
        "the checked-in UNIV-1278 fixture must be regenerated through nux-codegen",
    );
    let runtime = nux_binary::read_runtime_file(&first_bytes).unwrap();
    assert!(
        runtime
            .objects
            .iter()
            .filter_map(Option::as_ref)
            .any(|object| object.type_key == 31)
    );

    fs::remove_dir_all(root).unwrap();
}
