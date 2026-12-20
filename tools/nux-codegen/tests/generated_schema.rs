use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[test]
fn fl_e8_static_text_fixture_type_keys_are_in_the_generated_schema() {
    assert_eq!(
        nux_schema::definition_by_name("TextStyleFeature")
            .unwrap()
            .type_key
            .int,
        164
    );
    assert_eq!(
        nux_schema::definition_by_name("TextVariationModifier")
            .unwrap()
            .type_key
            .int,
        162
    );
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to)
        .unwrap_or_else(|err| panic!("failed to create {}: {err}", to.display()));
    for entry in std::fs::read_dir(from)
        .unwrap_or_else(|err| panic!("failed to read directory {}: {err}", from.display()))
    {
        let entry = entry.unwrap_or_else(|err| panic!("failed to read dir entry: {err}"));
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            // Copied Bazel runfiles can be read-only. Replace only the temporary
            // overlay destination rather than trying to overwrite its mode.
            if target.exists() {
                std::fs::remove_file(&target)
                    .unwrap_or_else(|err| panic!("failed to replace {}: {err}", target.display()));
            }
            std::fs::copy(entry.path(), &target)
                .unwrap_or_else(|err| panic!("failed to copy {}: {err}", entry.path().display()));
        }
    }
}

fn workspace_root() -> PathBuf {
    Path::new(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")))
        .join("../..")
}

#[test]
fn reached_text_alignment_and_obscured_need_no_forward_overlay() {
    let read = |path: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(workspace_root().join(path)).unwrap())
            .unwrap()
    };
    let current = read("defs/upstream-reconciliation/text/text_input.json");
    assert!(
        !workspace_root()
            .join("defs/upstream-overlay/text/text_input.json")
            .exists()
    );
    assert_eq!(current["properties"]["alignValue"]["key"]["int"], 222);
    assert_eq!(
        current["properties"]["verticalAlignValue"]["key"]["int"],
        1094
    );
    let obscured = &current["properties"]["obscured"];
    assert_eq!(obscured["key"]["int"], 1095);
    assert_eq!(obscured["type"], "bool");
    assert_eq!(obscured["initialValue"], "false");
    assert_eq!(obscured["bindable"], true);
}

fn reference_runtime_dir() -> PathBuf {
    std::env::var_os("RIVE_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/Users/levi/dev/oss/rive-runtime"))
}

#[test]
fn generated_schema_is_reproducible_from_cpp_defs() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    let expected_path = workspace_root().join("crates/nux-schema/src/generated/schema.rs");
    let actual_path = std::env::temp_dir().join(format!(
        "rive-rust-generated-schema-{}.rs",
        std::process::id()
    ));

    // `make schema` overlays the out-of-order upstream definitions on the
    // pinned defs; reproduce exactly that input.
    let defs_dir = std::env::temp_dir().join(format!(
        "rive-rust-generated-schema-defs-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&defs_dir);
    copy_dir(&workspace_root().join("defs/upstream-runtime"), &defs_dir);
    copy_dir(
        &workspace_root().join("defs/upstream-reconciliation"),
        &defs_dir,
    );
    copy_dir(&workspace_root().join("defs/upstream-overlay"), &defs_dir);

    let output = Command::new(env!("CARGO_BIN_EXE_nux-codegen"))
        .arg("--defs")
        .arg(&defs_dir)
        .arg("--out")
        .arg(&actual_path)
        .output()
        .unwrap_or_else(|err| panic!("failed to run nux-codegen: {err}"));

    assert!(
        output.status.success(),
        "nux-codegen failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    // The rustfmt `make fmt-check` formats with: Bazel's test PATH does not
    // reach it, so tools/bazel/runtime.py passes it as NUXIE_RUSTFMT.
    let rustfmt =
        Command::new(std::env::var_os("NUXIE_RUSTFMT").unwrap_or_else(|| "rustfmt".into()))
            .arg("--edition")
            .arg("2024")
            .arg(&actual_path)
            .output()
            .unwrap_or_else(|err| panic!("failed to run rustfmt: {err}"));
    assert!(
        rustfmt.status.success(),
        "rustfmt failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&rustfmt.stdout),
        String::from_utf8_lossy(&rustfmt.stderr)
    );

    let expected = std::fs::read_to_string(&expected_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", expected_path.display()));
    let actual = std::fs::read_to_string(&actual_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", actual_path.display()));
    let _ = std::fs::remove_file(&actual_path);
    let _ = std::fs::remove_dir_all(&defs_dir);

    if actual != expected {
        let mismatch = first_mismatch(&actual, &expected);
        panic!("checked-in generated schema differs from formatted nux-codegen output: {mismatch}");
    }
}

#[test]
fn pinned_seed_runtime_type_surface_is_explicitly_tracked() {
    // Audit the immutable last-public input separately from current headers.
    let defs_dir = workspace_root().join("defs/upstream-runtime");
    let mut files = Vec::new();
    collect_json_paths(&defs_dir, &mut files);

    let mut runtime_definition_count = 0usize;
    let mut runtime_property_count = 0usize;
    let mut declared_types = BTreeSet::new();
    let mut runtime_types = BTreeSet::new();
    let mut type_pairs = BTreeMap::<(String, Option<String>), usize>::new();
    let mut mixins = BTreeSet::new();
    let mut generics = BTreeSet::new();
    let mut generic_pass_throughs = BTreeSet::new();
    let mut exports_with_context = BTreeSet::new();

    for path in files {
        let contents = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
        let def: Value = serde_json::from_str(&contents)
            .unwrap_or_else(|err| panic!("failed to parse {}: {err}", path.display()));

        if !json_bool_or_default(&def, "runtime", true) || !json_key_fits_u16(&def) {
            continue;
        }
        let file = path
            .strip_prefix(&defs_dir)
            .unwrap_or_else(|err| panic!("failed to relativize {}: {err}", path.display()))
            .to_string_lossy()
            .replace('\\', "/");
        runtime_definition_count += 1;

        if let Some(raw_mixins) = def.get("mixins").and_then(Value::as_array) {
            mixins.insert((
                file.clone(),
                raw_mixins
                    .iter()
                    .map(|value| value.as_str().expect("mixin entry is a string").to_owned())
                    .collect::<Vec<_>>(),
            ));
        }
        if let Some(generic) = def.get("generic").and_then(Value::as_str) {
            generics.insert((file.clone(), generic.to_owned()));
        }
        if let Some(generic_pass_through) = def.get("genericPassThrough").and_then(Value::as_str) {
            generic_pass_throughs.insert((file.clone(), generic_pass_through.to_owned()));
        }
        if json_bool_or_default(&def, "exportsWithContext", false) {
            exports_with_context.insert(file.clone());
        }

        let Some(properties) = def.get("properties").and_then(Value::as_object) else {
            continue;
        };
        for property in properties.values() {
            if !json_bool_or_default(property, "runtime", true) || !json_key_fits_u16(property) {
                continue;
            }

            let declared = property
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_else(|| panic!("{} has runtime property with no type", path.display()));
            let runtime = property
                .get("typeRuntime")
                .and_then(Value::as_str)
                .unwrap_or(declared);
            let runtime_override = property
                .get("typeRuntime")
                .and_then(Value::as_str)
                .map(str::to_owned);

            runtime_property_count += 1;
            declared_types.insert(declared.to_owned());
            runtime_types.insert(runtime.to_owned());
            *type_pairs
                .entry((declared.to_owned(), runtime_override))
                .or_default() += 1;
        }
    }

    // The 9b331962 seed adds ScriptModuleAsset (1071) and its uint language
    // property (1087) to the 5892bb05 inventory, and the 7e450bdc wheel and
    // trackpad scrolling sync adds ScrollConstraint's scrollFlags (466) and
    // wheelInteractive (467). Folder remains in this raw historical seed;
    // current-runtime reconciliation is tested separately.
    assert_eq!(runtime_definition_count, 352);
    assert_eq!(runtime_property_count, 619);
    assert_eq!(
        declared_types,
        [
            "bool", "Bytes", "callback", "Color", "double", "Id", "int", "int16", "List<Id>",
            "String", "uint", "uint16", "uint8",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect::<BTreeSet<_>>(),
        "dev/defs declared property type surface changed; audit FieldKind::from_property before refreshing this list"
    );
    assert_eq!(
        runtime_types,
        [
            "bool", "Bytes", "callback", "Color", "double", "int", "int16", "String", "uint",
            "uint16", "uint8"
        ]
        .into_iter()
        .map(str::to_owned)
        .collect::<BTreeSet<_>>(),
        "dev/defs runtime property type surface changed; audit FieldKind::from_property before refreshing this list"
    );

    // ScrollConstraint's wheelInteractive (bool) and scrollFlags (uint8), from
    // the 7e450bdc sync: existing field kinds, decoded as before.
    let expected_pairs = [
        (("bool", None), 73usize),
        (("bool", Some("bool")), 1),
        (("Bytes", None), 4),
        (("callback", None), 4),
        (("Color", None), 7),
        (("double", None), 230),
        (("Id", Some("uint")), 83),
        (("int", Some("int")), 1),
        (("int16", None), 2),
        (("List<Id>", Some("Bytes")), 8),
        (("String", None), 23),
        (("String", Some("String")), 1),
        (("uint", None), 116),
        (("uint", Some("uint")), 4),
        (("uint16", None), 3),
        (("uint8", None), 59),
    ]
    .into_iter()
    .map(|((declared, runtime), count)| ((declared.to_owned(), runtime.map(str::to_owned)), count))
    .collect::<BTreeMap<_, _>>();

    assert_eq!(
        type_pairs, expected_pairs,
        "dev/defs declared/runtime type pair counts changed; audit schema generation and binary decoding assumptions before refreshing this list"
    );

    let expected_mixins = [
        ("artboard.json", vec!["publishable.json"]),
        (
            "shapes/paint/solid_color.json",
            vec!["shapes/paint/color_channels.json"],
        ),
        (
            "shapes/paint/gradient_stop.json",
            vec!["shapes/paint/color_channels.json"],
        ),
        (
            "script_input_viewmodel_property.json",
            vec!["script_input_common.json"],
        ),
        ("viewmodel/viewmodel.json", vec!["publishable.json"]),
    ]
    .into_iter()
    .map(|(file, values)| {
        (
            file.to_owned(),
            values.into_iter().map(str::to_owned).collect::<Vec<_>>(),
        )
    })
    .collect::<BTreeSet<_>>();
    assert_eq!(
        mixins, expected_mixins,
        "dev/defs mixin surface changed; audit generated Definition::mixins metadata"
    );

    let expected_generics = [
        (
            "animation/blend_state_1d.json",
            "animation/blend_animation_1d.json",
        ),
        (
            "animation/blend_state_direct.json",
            "animation/blend_animation_direct.json",
        ),
        (
            "animation/nested_state_machine.json",
            "animation/state_machine_resolver.json",
        ),
        ("shapes/cubic_vertex.json", "bones/cubic_weight.json"),
        ("shapes/straight_vertex.json", "bones/weight.json"),
    ]
    .into_iter()
    .map(|(file, generic)| (file.to_owned(), generic.to_owned()))
    .collect::<BTreeSet<_>>();
    assert_eq!(
        generics, expected_generics,
        "dev/defs generic surface changed; audit generated Definition::generic metadata"
    );

    assert_eq!(
        generic_pass_throughs,
        [(
            "shapes/path_vertex.json".to_owned(),
            "bones/weight.json".to_owned()
        )]
        .into_iter()
        .collect::<BTreeSet<_>>(),
        "dev/defs genericPassThrough surface changed; audit generated Definition::generic_pass_through metadata"
    );

    let expected_exports_with_context = [
        "animation/cubic_ease_interpolator.json",
        "animation/cubic_interpolator.json",
        "animation/cubic_value_interpolator.json",
        "animation/elastic_interpolator.json",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect::<BTreeSet<_>>();
    assert_eq!(
        exports_with_context, expected_exports_with_context,
        "dev/defs exportsWithContext surface changed; audit generated Definition::exports_with_context metadata"
    );
}

#[test]
fn pinned_seed_runtime_property_metadata_surface_is_explicitly_tracked() {
    let properties = runtime_json_properties(&workspace_root().join("defs/upstream-runtime"));
    // Includes ScriptModuleAsset.language (1087), added after 5892bb05, and
    // ScrollConstraint's scrollFlags (466) and wheelInteractive (467), from
    // the 7e450bdc wheel and trackpad scrolling sync.
    assert_eq!(properties.len(), 619);
    assert!(properties.iter().any(|entry| {
        entry.file == "assets/script_module_asset.json"
            && entry.name == "language"
            && entry.key == 1087
            && entry.property.get("type").and_then(Value::as_str) == Some("uint")
    }));

    let encoded = properties
        .iter()
        .filter(|entry| json_bool_or_default(&entry.property, "encoded", false))
        .map(|entry| (entry.file.clone(), entry.name.clone(), entry.key))
        .collect::<BTreeSet<_>>();
    let expected_encoded = [
        (
            "animation/listener_types/listener_input_type_viewmodel.json",
            "viewModelPathIds",
            963,
        ),
        (
            "animation/state_machine_fire_trigger.json",
            "viewModelPathIds",
            871,
        ),
        (
            "animation/state_machine_listener_single.json",
            "viewModelPathIds",
            868,
        ),
        ("assets/file_asset.json", "cdnUuid", 359),
        ("assets/file_asset_contents.json", "bytes", 212),
        ("assets/file_asset_contents.json", "signature", 911),
        (
            "data_bind/converters/data_converter_operation_viewmodel.json",
            "sourcePathIds",
            711,
        ),
        ("data_bind/data_bind_context.json", "sourcePathIds", 588),
        ("data_bind/data_bind_path.json", "path", 920),
        ("nested_artboard.json", "dataBindPathIds", 582),
        (
            "script_input_viewmodel_property.json",
            "dataBindPathIds",
            866,
        ),
        ("shapes/mesh.json", "triangleIndexBytes", 223),
    ]
    .into_iter()
    .map(|(file, name, key)| (file.to_owned(), name.to_owned(), key))
    .collect::<BTreeSet<_>>();
    assert_eq!(
        encoded, expected_encoded,
        "dev/defs encoded property surface changed; audit generated decode hooks and binary buffer helpers"
    );

    let alternates = properties
        .iter()
        .flat_map(|entry| {
            entry
                .property
                .get("key")
                .and_then(Value::as_object)
                .and_then(|key| key.get("alternates"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|alternate| {
                    (
                        entry.file.clone(),
                        entry.name.clone(),
                        entry.key,
                        alternate
                            .get("int")
                            .and_then(Value::as_u64)
                            .expect("alternate key has an integer"),
                        alternate
                            .get("string")
                            .and_then(Value::as_str)
                            .expect("alternate key has a string")
                            .to_owned(),
                    )
                })
        })
        .collect::<BTreeSet<_>>();
    let expected_alternates = [
        ("node.json", "x", 13, 9, "xArtboard"),
        ("node.json", "y", 14, 10, "yArtboard"),
    ]
    .into_iter()
    .map(|(file, name, key, alternate_key, alternate_name)| {
        (
            file.to_owned(),
            name.to_owned(),
            key,
            alternate_key,
            alternate_name.to_owned(),
        )
    })
    .collect::<BTreeSet<_>>();
    assert_eq!(
        alternates, expected_alternates,
        "dev/defs alternate key surface changed; audit generated property lookup and C++ deserialize-switch parity"
    );

    let passthrough = properties
        .iter()
        .filter(|entry| json_bool_or_default(&entry.property, "passthrough", false))
        .map(|entry| (entry.file.clone(), entry.name.clone(), entry.key))
        .collect::<BTreeSet<_>>();
    let expected_passthrough = [
        (
            "constraints/scrolling/scroll_constraint.json",
            "scrollPercentX",
            761,
        ),
        (
            "constraints/scrolling/scroll_constraint.json",
            "scrollPercentY",
            762,
        ),
        (
            "constraints/scrolling/scroll_constraint.json",
            "scrollIndex",
            763,
        ),
        (
            "constraints/scrolling/scroll_constraint.json",
            "velocityX",
            1023,
        ),
        (
            "constraints/scrolling/scroll_constraint.json",
            "velocityY",
            1024,
        ),
        (
            "constraints/scrolling/scroll_constraint.json",
            "scrollActive",
            1025,
        ),
        (
            "constraints/scrolling/scroll_constraint.json",
            "computedContentWidth",
            1069,
        ),
        (
            "constraints/scrolling/scroll_constraint.json",
            "computedContentHeight",
            1070,
        ),
        ("node.json", "computedLocalX", 806),
        ("node.json", "computedLocalY", 807),
        ("node.json", "computedWorldX", 808),
        ("node.json", "computedWorldY", 809),
        ("node.json", "computedRootX", 864),
        ("node.json", "computedRootY", 865),
        ("node.json", "computedWidth", 810),
        ("node.json", "computedHeight", 811),
        ("shapes/shape.json", "length", 781),
    ]
    .into_iter()
    .map(|(file, name, key)| (file.to_owned(), name.to_owned(), key))
    .collect::<BTreeSet<_>>();
    assert_eq!(
        passthrough, expected_passthrough,
        "dev/defs passthrough surface changed; audit generated deserializes/stores_field metadata"
    );

    let bitmasks = properties
        .iter()
        .filter_map(|entry| {
            let target = entry
                .property
                .get("passthroughForBitmask")
                .and_then(Value::as_str)?;
            let bit = entry
                .property
                .get("passthroughBit")
                .and_then(Value::as_u64)
                .expect("bitmask passthrough has passthroughBit");
            let width = entry
                .property
                .get("passthroughBitWidth")
                .and_then(Value::as_u64)
                .unwrap_or(1);
            Some((
                entry.file.clone(),
                entry.name.clone(),
                entry.key,
                target.to_owned(),
                bit,
                width,
            ))
        })
        .collect::<BTreeSet<_>>();
    let expected_bitmasks = [
        (
            "shapes/paint/color_channels.json",
            "colorRed",
            118,
            "colorValue",
            16,
            8,
        ),
        (
            "shapes/paint/color_channels.json",
            "colorGreen",
            136,
            "colorValue",
            8,
            8,
        ),
        (
            "shapes/paint/color_channels.json",
            "colorBlue",
            210,
            "colorValue",
            0,
            8,
        ),
        (
            "shapes/paint/color_channels.json",
            "colorAlpha",
            218,
            "colorValue",
            24,
            8,
        ),
        // ScrollConstraint stores wheelInteractive in scrollFlags bit 0, as
        // FocusData stores its flags (7e450bdc).
        (
            "constraints/scrolling/scroll_constraint.json",
            "wheelInteractive",
            467,
            "scrollFlags",
            0,
            1,
        ),
        ("focus_data.json", "canFocus", 953, "focusFlags", 0, 1),
        ("focus_data.json", "canTouch", 954, "focusFlags", 1, 1),
        ("focus_data.json", "canTraverse", 955, "focusFlags", 2, 1),
        (
            "semantic/semantic_data.json",
            "isCheckable",
            991,
            "traitFlags",
            2,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isChecked",
            998,
            "stateFlags",
            2,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isDisabled",
            1002,
            "stateFlags",
            6,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isEnablable",
            994,
            "traitFlags",
            5,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isExpandable",
            989,
            "traitFlags",
            0,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isExpanded",
            996,
            "stateFlags",
            0,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isFocusable",
            995,
            "traitFlags",
            6,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isFocused",
            1003,
            "stateFlags",
            7,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isHidden",
            1004,
            "stateFlags",
            8,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isLiveRegion",
            1005,
            "stateFlags",
            9,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isMixed",
            999,
            "stateFlags",
            3,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isModal",
            1007,
            "stateFlags",
            11,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isMultiline",
            1009,
            "stateFlags",
            13,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isObscured",
            1008,
            "stateFlags",
            12,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isReadOnly",
            1006,
            "stateFlags",
            10,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isRequirable",
            993,
            "traitFlags",
            4,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isRequired",
            1001,
            "stateFlags",
            5,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isSelectable",
            990,
            "traitFlags",
            1,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isSelected",
            997,
            "stateFlags",
            1,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isToggleable",
            992,
            "traitFlags",
            3,
            1,
        ),
        (
            "semantic/semantic_data.json",
            "isToggled",
            1000,
            "stateFlags",
            4,
            1,
        ),
        (
            "text/text.json",
            "verticalTrimBottomValue",
            1028,
            "verticalTrimValue",
            8,
            8,
        ),
        (
            "text/text.json",
            "verticalTrimTopValue",
            1027,
            "verticalTrimValue",
            0,
            8,
        ),
    ]
    .into_iter()
    .map(|(file, name, key, target, bit, width)| {
        (
            file.to_owned(),
            name.to_owned(),
            key,
            target.to_owned(),
            bit,
            width,
        )
    })
    .collect::<BTreeSet<_>>();
    assert_eq!(
        bitmasks, expected_bitmasks,
        "dev/defs bitmask passthrough surface changed; audit generated bitmask metadata and bool fallback behavior"
    );

    assert_eq!(
        properties
            .iter()
            .filter(|entry| json_bool_or_default(&entry.property, "bindable", false))
            .count(),
        279,
        "dev/defs bindable property count changed; audit generated bindable metadata"
    );

    assert_eq!(
        properties
            .iter()
            .filter(|entry| json_bool_or_default(&entry.property, "animates", false))
            .count(),
        232,
        "dev/defs animates property count changed; audit generated animates metadata and animation-keyed property support"
    );
    let animates_runtime_types = properties
        .iter()
        .filter(|entry| json_bool_or_default(&entry.property, "animates", false))
        .map(|entry| {
            entry
                .property
                .get("typeRuntime")
                .or_else(|| entry.property.get("type"))
                .and_then(Value::as_str)
                .unwrap_or_else(|| {
                    panic!(
                        "{}:{} has animates with no runtime type",
                        entry.file, entry.name
                    )
                })
        })
        .fold(BTreeMap::<String, usize>::new(), |mut counts, value| {
            *counts.entry(value.to_owned()).or_default() += 1;
            counts
        });
    let expected_animates_runtime_types = [
        ("bool", 28usize),
        ("callback", 4),
        ("Color", 4),
        ("double", 153),
        ("int16", 2),
        ("String", 6),
        ("uint", 18),
        ("uint16", 2),
        ("uint8", 15),
    ]
    .into_iter()
    .map(|(value, count)| (value.to_owned(), count))
    .collect::<BTreeMap<_, _>>();
    assert_eq!(
        animates_runtime_types, expected_animates_runtime_types,
        "dev/defs animates runtime-type surface changed; audit animation decoding and generated schema metadata"
    );

    assert_eq!(
        properties
            .iter()
            .filter(|entry| entry.property.get("group").is_some())
            .count(),
        73,
        "dev/defs group property count changed; audit generated group metadata"
    );
    assert_eq!(
        properties
            .iter()
            .filter(|entry| json_bool_or_default(&entry.property, "overrideGet", false))
            .count(),
        4,
        "dev/defs overrideGet property count changed; audit generated override_get metadata"
    );
    assert_eq!(
        properties
            .iter()
            .filter(|entry| json_bool_or_default(&entry.property, "virtual", false))
            .count(),
        1,
        "dev/defs virtual property count changed; audit generated virtual_ metadata"
    );
    assert_eq!(
        properties
            .iter()
            .filter(|entry| json_bool_or_default(&entry.property, "pureVirtual", false))
            .count(),
        2,
        "dev/defs pureVirtual property count changed; audit generated pure_virtual metadata"
    );
    assert_eq!(
        properties
            .iter()
            .filter(|entry| !json_effective_coop(&entry.property))
            .count(),
        8,
        "dev/defs coop/editorOnly property surface changed; audit generated coop metadata"
    );
    assert_eq!(
        properties
            .iter()
            .filter(|entry| entry.property.get("description").is_some())
            .count(),
        466, // ScriptModuleAsset.language adds one description in the pinned seed.
        "dev/defs description coverage changed; audit generated description metadata"
    );
    assert_eq!(
        properties
            .iter()
            .filter(|entry| entry.property.get("journal").is_some())
            .count(),
        3,
        "dev/defs journal annotation count changed; audit generated journal metadata"
    );
    assert_eq!(
        properties
            .iter()
            .filter(|entry| entry.property.get("records").is_some())
            .count(),
        1,
        "dev/defs records annotation count changed; audit generated records metadata"
    );
    assert_eq!(
        properties
            .iter()
            .filter(|entry| entry.property.get("parentable").is_some())
            .count(),
        2,
        "dev/defs parentable annotation count changed; audit generated parentable metadata"
    );
    assert_eq!(
        properties
            .iter()
            .filter(|entry| {
                json_bool_or_default(&entry.property, "exportsToRuntimeConditionally", false)
            })
            .count(),
        2,
        "dev/defs exportsToRuntimeConditionally property count changed; audit generated conditional export metadata"
    );
    assert_eq!(
        properties
            .iter()
            .filter(|entry| entry.property.get("initialValue").is_some())
            .count(),
        // ScriptModuleAsset.language has initialValue "0", and ScrollConstraint.scrollFlags
        // "1" (7e450bdc), which the generated stored-field initializer sets.
        574,
        "dev/defs initialValue coverage changed; audit generated stored-field initializers"
    );

    let runtime_initial_values = properties
        .iter()
        .filter_map(|entry| {
            entry
                .property
                .get("initialValueRuntime")
                .and_then(Value::as_str)
        })
        .fold(BTreeMap::<String, usize>::new(), |mut counts, value| {
            *counts.entry(value.to_owned()).or_default() += 1;
            counts
        });
    let expected_runtime_initial_values = [("-1", 74usize), ("0", 10), ("false", 3), ("true", 1)]
        .into_iter()
        .map(|(value, count)| (value.to_owned(), count))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(
        runtime_initial_values, expected_runtime_initial_values,
        "dev/defs initialValueRuntime surface changed; audit runtime stored-field initializer parsing"
    );
}

#[test]
fn invalid_bitmask_passthrough_metadata_is_rejected_like_cpp_generator() {
    let cases = [
        (
            "host_mask_out_of_range",
            r#"{
              "name": "HostChannels", "isMixin": true,
              "key": { "int": 5000, "string": "hostchannels" },
              "properties": { "channel": {
                "type": "uint", "key": { "int": 5001, "string": "channel" },
                "passthroughForBitmask": "colorValue",
                "passthroughBit": 25, "passthroughBitWidth": 8
              } }
            }"#,
            "passthroughBit/passthroughBitWidth must fit in 0..32",
        ),
        (
            "missing_target",
            r#"
            {
              "name": "TestObject",
              "key": { "int": 5000, "string": "test" },
              "properties": {
                "field": {
                  "type": "bool",
                  "key": { "int": 5001, "string": "field" },
                  "passthroughForBitmask": "flags",
                  "passthroughBit": 0
                }
              }
            }
            "#,
            "target \"flags\" not found",
        ),
        (
            "target_not_uint",
            r#"
            {
              "name": "TestObject",
              "key": { "int": 5000, "string": "test" },
              "properties": {
                "flags": {
                  "type": "bool",
                  "key": { "int": 5001, "string": "flags" }
                },
                "field": {
                  "type": "bool",
                  "key": { "int": 5002, "string": "field" },
                  "passthroughForBitmask": "flags",
                  "passthroughBit": 0
                }
              }
            }
            "#,
            "target \"flags\" must be uint",
        ),
        (
            "bool_width",
            r#"
            {
              "name": "TestObject",
              "key": { "int": 5000, "string": "test" },
              "properties": {
                "flags": {
                  "type": "uint",
                  "key": { "int": 5001, "string": "flags" }
                },
                "field": {
                  "type": "bool",
                  "key": { "int": 5002, "string": "field" },
                  "passthroughForBitmask": "flags",
                  "passthroughBit": 0,
                  "passthroughBitWidth": 2
                }
              }
            }
            "#,
            "bool passthroughForBitmask must have width 1",
        ),
        (
            "uint_missing_width",
            r#"
            {
              "name": "TestObject",
              "key": { "int": 5000, "string": "test" },
              "properties": {
                "flags": {
                  "type": "uint",
                  "key": { "int": 5001, "string": "flags" }
                },
                "field": {
                  "type": "uint",
                  "key": { "int": 5002, "string": "field" },
                  "passthroughForBitmask": "flags",
                  "passthroughBit": 0
                }
              }
            }
            "#,
            "uint passthroughForBitmask requires passthroughBitWidth >= 1",
        ),
        (
            "overlap",
            r#"
            {
              "name": "TestObject",
              "key": { "int": 5000, "string": "test" },
              "properties": {
                "flags": {
                  "type": "uint",
                  "key": { "int": 5001, "string": "flags" }
                },
                "first": {
                  "type": "bool",
                  "key": { "int": 5002, "string": "first" },
                  "passthroughForBitmask": "flags",
                  "passthroughBit": 0
                },
                "second": {
                  "type": "bool",
                  "key": { "int": 5003, "string": "second" },
                  "passthroughForBitmask": "flags",
                  "passthroughBit": 0
                }
              }
            }
            "#,
            "overlapping passthrough bit ranges",
        ),
    ];

    for (name, def, expected_stderr) in cases {
        let defs_dir = write_codegen_defs_fixture(name, def);
        let out_path = defs_dir.join("schema.rs");
        let output = run_codegen(&defs_dir, &out_path);
        let _ = std::fs::remove_dir_all(&defs_dir);

        assert!(
            !output.status.success(),
            "nux-codegen unexpectedly accepted invalid bitmask fixture {name}"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(expected_stderr),
            "expected stderr for {name} to contain {expected_stderr:?}\nstderr:\n{stderr}"
        );
    }
}

#[test]
fn runtime_mixins_are_separate_interfaces_with_exact_consumer_lookup() {
    let defs_dir = write_codegen_defs_fixture_files(
        "runtime_mixins",
        &[
            (
                "channels.json",
                r#"{
              "name": "HostChannels", "isMixin": true, "abstract": true,
              "key": { "int": 5000, "string": "hostchannels" },
              "properties": { "channel": {
                "type": "uint", "key": { "int": 5001, "string": "channel" },
                "passthroughForBitmask": "colorValue", "passthroughBit": 16,
                "passthroughBitWidth": 8
              } }
            }"#,
            ),
            (
                "first.json",
                r#"{
              "name": "First", "key": { "int": 5002, "string": "first" },
              "mixin": "channels.json", "mixins": ["absent_editor_mixin.json"],
              "properties": { "colorValue": {
                "type": "Color", "key": { "int": 5002, "string": "color" }
              } }
            }"#,
            ),
            (
                "second.json",
                r#"{
              "name": "Second", "key": { "int": 5003, "string": "second" },
              "mixins": ["channels.json"]
            }"#,
            ),
            (
                "child.json",
                r#"{
              "name": "Child", "key": { "int": 5004, "string": "child" },
              "extends": "first.json"
            }"#,
            ),
        ],
    );
    let out_path = defs_dir.join("schema.rs");
    let output = run_codegen(&defs_dir, &out_path);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let generated = std::fs::read_to_string(&out_path).unwrap();
    let _ = std::fs::remove_dir_all(&defs_dir);
    let object_kinds = generated
        .split("pub enum ObjectKind {")
        .nth(1)
        .unwrap()
        .split('}')
        .next()
        .unwrap();
    assert!(!object_kinds.contains("HostChannels"));
    assert!(generated.contains("RuntimeMixin { name: \"HostChannels\""));
    assert!(
        generated.contains("static DEF_0_RUNTIME_MIXINS: &[&RuntimeMixin] = &[&RUNTIME_MIXINS[0]]")
    );
    assert!(
        generated.contains("static DEF_1_RUNTIME_MIXINS: &[&RuntimeMixin] = &[&RUNTIME_MIXINS[0]]")
    );
    assert!(generated.contains("5002 => DEF_0_RUNTIME_MIXINS"));
    assert!(generated.contains("5003 => DEF_1_RUNTIME_MIXINS"));
    assert!(!generated.contains("DEF_2_RUNTIME_MIXINS"));
    assert!(!generated.contains("5004 => DEF_"));
    assert!(generated.contains("for mixin in runtime_mixins_for_type_key(type_key)"));
    assert!(generated.contains("(5001, 8),"));
    assert!(generated.contains("deserializes: false,\n        stores_field: false"));
    assert!(generated.contains("host_provided: true"));
}

#[test]
fn bitmask_passthrough_accepts_color_targets_and_unresolved_mixin_hosts() {
    for (name, def, host_provided) in [
        (
            "color_target",
            r#"{
          "name": "ColorObject", "key": { "int": 5000, "string": "colorobject" },
          "properties": {
            "colorValue": { "type": "Color", "key": { "int": 5001, "string": "colorvalue" } },
            "channel": { "type": "uint", "key": { "int": 5002, "string": "channel" },
              "passthroughForBitmask": "colorValue", "passthroughBit": 24, "passthroughBitWidth": 8 }
          }
        }"#,
            false,
        ),
        // Property.make removes runtime:false properties before host resolution.
        (
            "editor_only_mask_still_uses_host",
            r#"{
          "name": "HostChannels", "isMixin": true, "key": { "int": 5000, "string": "hostchannels" },
          "properties": {
            "colorValue": { "type": "Color", "runtime": false,
              "key": { "int": 5001, "string": "colorvalue" } },
            "channel": { "type": "uint", "key": { "int": 5002, "string": "channel" },
              "passthroughForBitmask": "colorValue", "passthroughBit": 24, "passthroughBitWidth": 8 }
          }
        }"#,
            true,
        ),
        // Source overlap validation only visits resolved same-definition masks.
        (
            "overlapping_host_views",
            r#"{
          "name": "HostChannels", "isMixin": true, "key": { "int": 5000, "string": "hostchannels" },
          "properties": {
            "first": { "type": "uint", "key": { "int": 5001, "string": "first" },
              "passthroughForBitmask": "colorValue", "passthroughBit": 24, "passthroughBitWidth": 8 },
            "second": { "type": "uint", "key": { "int": 5002, "string": "second" },
              "passthroughForBitmask": "colorValue", "passthroughBit": 24, "passthroughBitWidth": 8 }
          }
        }"#,
            true,
        ),
    ] {
        let defs_dir = write_codegen_defs_fixture(name, def);
        let out_path = defs_dir.join("schema.rs");
        let output = run_codegen(&defs_dir, &out_path);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let generated = std::fs::read_to_string(&out_path).unwrap();
        assert!(generated.contains(&format!("host_provided: {host_provided}")));
        if name != "color_target" {
            // Mixin-only schemas have zero concrete ObjectKind variants and must
            // omit `#[repr(u16)]` (E0084) and compile cleanly as Rust.
            assert!(
                !generated.contains("#[repr(u16)]"),
                "{name}: zero-variant ObjectKind must not emit #[repr(u16)]"
            );
            assert!(
                generated.contains("match self {}"),
                "{name}: zero-variant ObjectKind::definition must diverge via `match self {{}}`"
            );
            let lib_rs = defs_dir.join("harness.rs");
            std::fs::write(
                &lib_rs,
                r#"#![allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind { Bool, Bytes, Callback, Color, Double, Int, String, Uint }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreRegistryFieldKind { Uint, Int, StringOrBytes, Double, Color, Bool }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key { pub int: u16, pub name: &'static str }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitmaskPassthrough {
    pub target: &'static str,
    pub bit: u8,
    pub width: u8,
    pub host_provided: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeMixin {
    pub name: &'static str,
    pub file: &'static str,
    pub properties: &'static [Property],
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Property {
    pub name: &'static str,
    pub key: Key,
    pub alternates: &'static [Key],
    pub declared_type: &'static str,
    pub runtime_type: FieldKind,
    #[cfg(feature = "schema-metadata")]
    pub description: Option<&'static str>,
    pub initial_value: Option<&'static str>,
    pub initial_value_runtime: Option<&'static str>,
    #[cfg(feature = "schema-metadata")]
    pub group: Option<&'static str>,
    #[cfg(feature = "schema-metadata")]
    pub sidecar: Option<&'static str>,
    pub nullable: bool,
    pub override_set: bool,
    pub override_get: bool,
    pub virtual_: bool,
    pub editor_only: bool,
    pub coop: bool,
    pub with_rive_tools_only: bool,
    pub stores_data: bool,
    pub deserializes: bool,
    pub stores_field: bool,
    pub encoded: bool,
    pub bindable: bool,
    pub animates: bool,
    pub computed: bool,
    #[cfg(feature = "schema-metadata")]
    pub journal: Option<bool>,
    #[cfg(feature = "schema-metadata")]
    pub parentable: Option<i64>,
    #[cfg(feature = "schema-metadata")]
    pub records: Option<bool>,
    pub exports_to_runtime_conditionally: bool,
    pub pure_virtual: bool,
    pub passthrough: bool,
    pub bitmask_passthrough: Option<BitmaskPassthrough>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Definition {
    pub name: &'static str,
    pub rust_variant: &'static str,
    pub file: &'static str,
    pub type_key: Key,
    pub runtime_parent: Option<&'static str>,
    pub raw_parent_file: Option<&'static str>,
    pub mixins: &'static [&'static str],
    pub generic: Option<&'static str>,
    pub generic_pass_through: Option<&'static str>,
    pub exports_with_context: bool,
    pub abstract_: bool,
    pub cloneable: bool,
    pub properties: &'static [Property],
    pub ancestors: &'static [&'static str],
}
pub mod generated {
    include!("schema.rs");
}
"#,
            )
            .unwrap();
            let rustc = std::env::var_os("RUSTC")
                .or_else(|| {
                    std::env::var_os("NUXIE_RUSTFMT")
                        .and_then(|p| PathBuf::from(p).parent().map(|d| d.join("rustc").into_os_string()))
                        .filter(|p| Path::new(p).is_file())
                })
                .unwrap_or_else(|| "rustc".into());
            for extra_args in [&[][..], &["--cfg", "feature=\"schema-metadata\""][..]] {
                let out_rlib = defs_dir.join("libharness.rlib");
                let compile = Command::new(&rustc)
                    .arg("--crate-type=lib")
                    .arg("--edition=2024")
                    .args(extra_args)
                    .arg(&lib_rs)
                    .arg("-o")
                    .arg(&out_rlib)
                    .output()
                    .unwrap_or_else(|err| panic!("failed to run rustc for {name}: {err}"));
                assert!(
                    compile.status.success(),
                    "mixin-only schema {name} failed to compile ({extra_args:?}):\n{}",
                    String::from_utf8_lossy(&compile.stderr)
                );
            }
        }
        let _ = std::fs::remove_dir_all(&defs_dir);
    }
}

#[test]
fn editor_only_script_export_stamps_do_not_enter_the_runtime_schema() {
    let defs_dir = write_codegen_defs_fixture_files(
        "editor_only_script_export_stamps",
        &[
            (
                "backboard.json",
                r#"
                {
                  "name": "Backboard",
                  "key": { "int": 23, "string": "backboard" },
                  "properties": {
                    "scriptEdgesVerifiedVersion": {
                      "type": "uint",
                      "initialValue": "0",
                      "key": { "int": 1042, "string": "scriptedgesverifiedversion" },
                      "runtime": false,
                      "journal": false
                    }
                  }
                }
                "#,
            ),
            (
                "script_asset.json",
                r#"
                {
                  "name": "ScriptAsset",
                  "key": { "int": 529, "string": "scriptasset" },
                  "properties": {
                    "scriptProtocolValue": {
                      "type": "uint",
                      "initialValue": "0",
                      "key": { "int": 1035, "string": "scriptprotocolvalue" },
                      "runtime": false,
                      "journal": false
                    }
                  }
                }
                "#,
            ),
        ],
    );
    let out_path = defs_dir.join("schema.rs");
    let output = run_codegen(&defs_dir, &out_path);
    assert!(
        output.status.success(),
        "nux-codegen failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let generated = std::fs::read_to_string(&out_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", out_path.display()));
    let _ = std::fs::remove_dir_all(&defs_dir);

    assert!(generated.contains("name: \"Backboard\""));
    assert!(generated.contains("name: \"ScriptAsset\""));
    assert!(!generated.contains("scriptEdgesVerifiedVersion"));
    assert!(!generated.contains("scriptProtocolValue"));
    assert!(!generated.contains("property_key: 1042"));
    assert!(!generated.contains("property_key: 1035"));
}

#[test]
fn duplicate_and_reserved_keys_are_rejected_like_cpp_generator() {
    let cases = [
        (
            "duplicate_type_key",
            vec![
                (
                    "first.json",
                    r#"
                    {
                      "name": "First",
                      "key": { "int": 5000, "string": "first" }
                    }
                    "#,
                ),
                (
                    "second.json",
                    r#"
                    {
                      "name": "Second",
                      "key": { "int": 5000, "string": "second" }
                    }
                    "#,
                ),
            ],
            "duplicate definition type key 5000",
        ),
        (
            "reserved_property_key",
            vec![(
                "test.json",
                r#"
                {
                  "name": "TestObject",
                  "key": { "int": 5000, "string": "test" },
                  "properties": {
                    "field": {
                      "type": "uint",
                      "key": { "int": 2, "string": "field" }
                    }
                  }
                }
                "#,
            )],
            "ids less than 3 are reserved",
        ),
        (
            "duplicate_property_key",
            vec![
                (
                    "first.json",
                    r#"
                    {
                      "name": "First",
                      "key": { "int": 5000, "string": "first" },
                      "properties": {
                        "field": {
                          "type": "uint",
                          "key": { "int": 5002, "string": "field" }
                        }
                      }
                    }
                    "#,
                ),
                (
                    "second.json",
                    r#"
                    {
                      "name": "Second",
                      "key": { "int": 5001, "string": "second" },
                      "properties": {
                        "other": {
                          "type": "uint",
                          "key": { "int": 5002, "string": "other" }
                        }
                      }
                    }
                    "#,
                ),
            ],
            "duplicate property key 5002",
        ),
    ];

    for (name, files, expected_stderr) in cases {
        let defs_dir = write_codegen_defs_fixture_files(name, &files);
        let out_path = defs_dir.join("schema.rs");
        let output = run_codegen(&defs_dir, &out_path);
        let _ = std::fs::remove_dir_all(&defs_dir);

        assert!(
            !output.status.success(),
            "nux-codegen unexpectedly accepted invalid key fixture {name}"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(expected_stderr),
            "expected stderr for {name} to contain {expected_stderr:?}\nstderr:\n{stderr}"
        );
    }
}

// A synthetic upstream pair for the `augments` tests: Child extends Parent.
const AUGMENTS_PARENT: &str = r#"
{
  "name": "Parent",
  "key": { "int": 5000, "string": "parent" },
  "properties": {
    "parentValue": {
      "type": "uint",
      "initialValue": "0",
      "key": { "int": 5002, "string": "parentvalue" }
    }
  }
}
"#;

const AUGMENTS_CHILD: &str = r#"
{
  "name": "Child",
  "key": { "int": 5001, "string": "child" },
  "extends": "parent.json",
  "properties": {
    "childValue": {
      "type": "double",
      "initialValue": "0",
      "key": { "int": 5003, "string": "childvalue" }
    }
  }
}
"#;

fn augments_file(target: &str, property: &str, key: u64, extra: &str) -> String {
    format!(
        r#"
        {{
          "augments": "{target}",{extra}
          "properties": {{
            "{property}": {{
              "type": "bool",
              "initialValue": "false",
              "key": {{ "int": {key}, "string": "{lower}" }}
            }}
          }}
        }}
        "#,
        lower = property.to_lowercase()
    )
}

// Runs the generator over the synthetic pair with one augmentation. The
// extensions folder sits beside the defs folder: `Schema::load` reads every
// JSON file under the defs folder as an upstream definition.
fn run_codegen_over_augmentation(name: &str, augmentation: &str) -> (Output, String) {
    let defs_dir = write_codegen_defs_fixture_files(
        name,
        &[
            ("parent.json", AUGMENTS_PARENT),
            ("child.json", AUGMENTS_CHILD),
        ],
    );
    let extensions = defs_dir.with_file_name(format!(
        "{}-extensions",
        defs_dir.file_name().unwrap().to_string_lossy()
    ));
    let _ = std::fs::remove_dir_all(&extensions);
    std::fs::create_dir_all(&extensions)
        .unwrap_or_else(|err| panic!("failed to create {}: {err}", extensions.display()));
    std::fs::write(extensions.join("augmentation.json"), augmentation)
        .unwrap_or_else(|err| panic!("failed to write augmentation.json: {err}"));
    let out_path = defs_dir.join("schema.rs");
    let output = run_codegen_with_extensions(&defs_dir, &extensions, &out_path);
    let generated = std::fs::read_to_string(&out_path).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&defs_dir);
    let _ = std::fs::remove_dir_all(&extensions);
    (output, generated)
}

fn assert_augmentation_refused(name: &str, augmentation: &str, expected_stderr: &str) {
    let (output, _) = run_codegen_over_augmentation(name, augmentation);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "nux-codegen unexpectedly accepted augmentation {name}\nstderr:\n{stderr}"
    );
    assert!(
        stderr.contains(expected_stderr),
        "expected stderr for {name} to contain {expected_stderr:?}\nstderr:\n{stderr}"
    );
}

#[test]
fn augments_merge_into_their_upstream_definition_and_its_children() {
    let (output, generated) = run_codegen_over_augmentation(
        "augments_merge",
        &augments_file("parent.json", "isHeld", 60023, ""),
    );
    assert!(
        output.status.success(),
        "nux-codegen failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    // Parent (5000, def 0) owns the augmented property (60023) and its own (5002),
    // and Child (5001, def 1) sees Parent via DEF_ANCESTOR_INDEX_POOL beside its own (5003).
    assert!(
        generated.contains("(5002, 0), (60023, 1),"),
        "Parent does not own its original + augmented property:\n{generated}"
    );
    assert!(
        generated.contains("(5003, 0),"),
        "Child does not own its own property:\n{generated}"
    );
    assert!(
        generated.contains("static DEF_ANCESTOR_INDEX_POOL: &[u16] = &[\n    0,\n];"),
        "Child does not point to Parent in DEF_ANCESTOR_INDEX_POOL:\n{generated}"
    );
    assert!(
        generated.contains("static DEF_ANCESTOR_RANGES: &[(u16, u16)] = &[\n    (0, 0), (0, 1),\n];"),
        "Child ancestor range does not include Parent:\n{generated}"
    );
    assert!(generated.contains("(60023, 1),"));
    assert_eq!(generated.matches("name: \"isHeld\"").count(), 1);
    // The augmentation is not a definition of its own.
    assert!(!generated.contains("nuxie/"));
    assert_eq!(generated.matches("type_key: Key {").count(), 2);
}

#[test]
fn augments_naming_an_unknown_or_nuxie_file_are_refused() {
    assert_augmentation_refused(
        "augments_unknown_target",
        &augments_file("missing.json", "isHeld", 60023, ""),
        "nuxie/augmentation.json augments missing.json, which is not an upstream definition",
    );
    assert_augmentation_refused(
        "augments_nuxie_target",
        &augments_file("nuxie/augmentation.json", "isHeld", 60023, ""),
        "nuxie/augmentation.json augments nuxie/augmentation.json, which is not an upstream definition",
    );
}

#[test]
fn augments_reusing_a_property_name_of_the_target_or_an_ancestor_are_refused() {
    assert_augmentation_refused(
        "augments_name_in_target",
        &augments_file("child.json", "childValue", 60023, ""),
        "nuxie/augmentation.json: property childValue already exists on child.json",
    );
    assert_augmentation_refused(
        "augments_name_in_ancestor",
        &augments_file("child.json", "parentValue", 60023, ""),
        "nuxie/augmentation.json: property parentValue already exists on parent.json",
    );
}

#[test]
fn augments_reusing_a_property_name_of_a_descendant_are_refused() {
    assert_augmentation_refused(
        "augments_name_in_descendant",
        &augments_file("parent.json", "childValue", 60023, ""),
        "nuxie/augmentation.json: property childValue already exists on child.json",
    );
}

#[test]
fn augments_keys_outside_the_nuxie_band_are_refused() {
    // A guard: today's namespace check already refuses this key. It must stay
    // ahead of the augmentation split, so an augmented key is held to the band.
    assert_augmentation_refused(
        "augments_key_outside_band",
        &augments_file("parent.json", "isHeld", 5004, ""),
        "nuxie/augmentation.json: Nuxie key 5004 must be in 60000..=65535",
    );
}

#[test]
fn augments_carrying_name_key_or_extends_are_refused() {
    for (case, extra, field) in [
        ("name", r#" "name": "Augmented","#, "name"),
        (
            "key",
            r#" "key": { "int": 60030, "string": "augmented" },"#,
            "key",
        ),
        ("extends", r#" "extends": "parent.json","#, "extends"),
    ] {
        assert_augmentation_refused(
            &format!("augments_carrying_{case}"),
            &augments_file("parent.json", "isHeld", 60023, extra),
            &format!(
                "nuxie/augmentation.json: an augments file carries only properties, not {field}"
            ),
        );
    }
}

#[test]
fn uint8_and_uint64_share_uint_registry_metadata_without_losing_declared_width() {
    let defs_dir = write_codegen_defs_fixture(
        "uint_width_aliases",
        r#"
        {
          "name": "TestObject",
          "key": { "int": 5000, "string": "test" },
          "properties": {
            "compact": {
              "type": "uint8",
              "key": { "int": 5001, "string": "compact" }
            },
            "wide": {
              "type": "uint64",
              "key": { "int": 5002, "string": "wide" }
            }
          }
        }
        "#,
    );
    let out_path = defs_dir.join("schema.rs");
    let output = run_codegen(&defs_dir, &out_path);
    assert!(
        output.status.success(),
        "nux-codegen failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let generated = std::fs::read_to_string(&out_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", out_path.display()));
    let _ = std::fs::remove_dir_all(&defs_dir);

    assert!(generated.contains("(5001, 8),"));
    assert!(generated.contains("(5002, 8),"));
    assert!(generated.contains("declared_type: \"uint8\",\n        runtime_type: FieldKind::Uint"));
    assert!(
        generated.contains("declared_type: \"uint64\",\n        runtime_type: FieldKind::Uint")
    );
    assert!(generated.contains("core_registry_setter_field_kind_by_property_key"));
    assert!(generated.contains("core_registry_getter_field_kind_by_property_key"));
}

fn first_mismatch(actual: &str, expected: &str) -> String {
    for (index, (actual, expected)) in actual.lines().zip(expected.lines()).enumerate() {
        if actual != expected {
            return format!(
                "line {} actual {:?}, expected {:?}",
                index + 1,
                actual,
                expected
            );
        }
    }

    format!(
        "line counts differ: actual {}, expected {}",
        actual.lines().count(),
        expected.lines().count()
    )
}

fn write_codegen_defs_fixture(name: &str, def: &str) -> PathBuf {
    write_codegen_defs_fixture_files(name, &[("test.json", def)])
}

fn write_codegen_defs_fixture_files(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rive-rust-codegen-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)
        .unwrap_or_else(|err| panic!("failed to create {}: {err}", dir.display()));
    for (file, contents) in files {
        std::fs::write(dir.join(file), contents)
            .unwrap_or_else(|err| panic!("failed to write {file} in {}: {err}", dir.display()));
    }
    dir
}

fn run_codegen(defs_dir: &Path, out_path: &Path) -> Output {
    // Synthetic upstream schemas intentionally omit Image/DrawableAsset.
    // Exercise only their supplied definitions; the full-schema test above
    // retains the default Nuxie extensions and checks reproducibility.
    let extensions = defs_dir.join("empty-extensions");
    std::fs::create_dir_all(&extensions).unwrap();
    Command::new(env!("CARGO_BIN_EXE_nux-codegen"))
        .arg("--extensions")
        .arg(extensions)
        .arg("--defs")
        .arg(defs_dir)
        .arg("--out")
        .arg(out_path)
        .output()
        .unwrap_or_else(|err| panic!("failed to run nux-codegen: {err}"))
}

fn run_codegen_with_extensions(defs_dir: &Path, extensions: &Path, out_path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_nux-codegen"))
        .arg("--extensions")
        .arg(extensions)
        .arg("--defs")
        .arg(defs_dir)
        .arg("--out")
        .arg(out_path)
        .output()
        .unwrap_or_else(|err| panic!("failed to run nux-codegen: {err}"))
}

#[derive(Debug)]
struct RuntimeJsonProperty {
    file: String,
    name: String,
    key: u64,
    property: Value,
}

fn runtime_json_properties(defs_dir: &Path) -> Vec<RuntimeJsonProperty> {
    let mut files = Vec::new();
    collect_json_paths(defs_dir, &mut files);
    files.sort();

    let mut properties = Vec::new();
    for path in files {
        let contents = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
        let def: Value = serde_json::from_str(&contents)
            .unwrap_or_else(|err| panic!("failed to parse {}: {err}", path.display()));
        if !json_bool_or_default(&def, "runtime", true) || !json_key_fits_u16(&def) {
            continue;
        }

        let Some(raw_properties) = def.get("properties").and_then(Value::as_object) else {
            continue;
        };
        for (name, property) in raw_properties {
            if !json_bool_or_default(property, "runtime", true) || !json_key_fits_u16(property) {
                continue;
            }
            let key = property
                .get("key")
                .and_then(Value::as_object)
                .and_then(|key| key.get("int"))
                .and_then(Value::as_u64)
                .expect("runtime property key already validated");
            let file = path
                .strip_prefix(defs_dir)
                .unwrap_or_else(|err| panic!("failed to relativize {}: {err}", path.display()))
                .to_string_lossy()
                .replace('\\', "/");
            properties.push(RuntimeJsonProperty {
                file,
                name: name.clone(),
                key,
                property: property.clone(),
            });
        }
    }

    properties
}

fn collect_json_paths(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("failed to read directory {}: {err}", dir.display()));
    for entry in entries {
        let entry =
            entry.unwrap_or_else(|err| panic!("failed to read entry in {}: {err}", dir.display()));
        let path = entry.path();
        if path.is_dir() {
            collect_json_paths(&path, out);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            out.push(path);
        }
    }
}

fn json_bool_or_default(value: &Value, field: &str, default: bool) -> bool {
    value.get(field).and_then(Value::as_bool).unwrap_or(default)
}

fn json_effective_coop(value: &Value) -> bool {
    value
        .get("coop")
        .and_then(Value::as_bool)
        .unwrap_or(!json_bool_or_default(value, "editorOnly", false))
}

fn json_key_fits_u16(value: &Value) -> bool {
    value
        .get("key")
        .and_then(Value::as_object)
        .and_then(|key| key.get("int"))
        .and_then(Value::as_u64)
        .is_some_and(|key| u16::try_from(key).is_ok())
}
