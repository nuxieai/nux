#![cfg(feature = "schema-metadata")]

use nux_schema::{
    CoreRegistryFieldKind, FieldKind, Property, RuntimeMixin, StoredFieldInitializer, UintStorage,
    core_registry_field_kind_by_property_key, core_registry_getter_field_kind_by_property_key,
    core_registry_setter_field_kind_by_property_key,
    generated::{DEFINITIONS, RUNTIME_MIXINS},
    is_callback_property_key, object_supports_property,
};

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn read_cpp_runtime_source(path: impl AsRef<Path>) -> std::io::Result<String> {
    std::fs::read_to_string(path).map(|source| cpp_runtime_source(&source))
}

// Select the actual non-editor branches before inspecting declarations/bodies.
// This deliberately does not load editor _ext.inl files or pretend their
// members are runtime storage. Unknown conditionals fail rather than silently
// removing code from the comparison.
fn cpp_runtime_source(source: &str) -> String {
    let mut branches = Vec::<bool>::new();
    let mut selected = String::new();
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed == "#ifdef WITH_RIVE_EDITOR" {
            branches.push(false);
        } else if trimmed == "#ifndef WITH_RIVE_EDITOR" || trimmed.starts_with("#ifndef _RIVE_") {
            branches.push(true);
        } else if trimmed == "#else" {
            let branch = branches.last_mut().expect("matched C++ #else");
            *branch = !*branch;
        } else if trimmed == "#endif" {
            branches.pop().expect("matched C++ #endif");
        } else {
            assert!(
                !trimmed.starts_with("#if") && !trimmed.starts_with("#elif"),
                "unrecognized generated C++ conditional: {trimmed}"
            );
            if branches.iter().all(|active| *active) {
                selected.push_str(line);
                selected.push('\n');
            }
        }
    }
    assert!(
        branches.is_empty(),
        "unterminated generated C++ conditional"
    );

    // Expand exactly the non-editor definitions in core/editor_hooks.hpp.
    // Calls can span lines; balance parentheses instead of discarding a line
    // that might contain a callback or the start of the next method.
    let mut result = String::new();
    let mut remaining = selected.as_str();
    while let Some(start) = remaining.find("RIVE_EDITOR_") {
        result.push_str(&remaining[..start]);
        let invocation = &remaining[start..];
        let open = invocation.find('(').expect("editor hook invocation");
        let name = invocation[..open].trim();
        let mut depth = 1;
        let mut close = None;
        for (offset, ch) in invocation[open + 1..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(open + 1 + offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close = close.expect("terminated editor hook invocation");
        let after = invocation[close + 1..].trim_start();
        remaining = after.strip_prefix(';').expect("editor hook semicolon");
        match name {
            "RIVE_EDITOR_CHANGED" => {
                result.push_str(&invocation[open + 1..close]);
                result.push(';');
            }
            "RIVE_EDITOR_CHANGING"
            | "RIVE_EDITOR_STRING_CHANGING"
            | "RIVE_EDITOR_FRACTIONAL_INDEX_CHANGING"
            | "RIVE_EDITOR_COPY"
            | "RIVE_EDITOR_COPY_VALIDATED"
            | "RIVE_EDITOR_DESERIALIZE" => {}
            _ => panic!("unrecognized editor hook {name}"),
        }
    }
    result.push_str(remaining);
    result
}

#[test]
fn cpp_runtime_projection_selects_guards_and_preserves_changed_callback() {
    let source = "#ifndef _RIVE_EXAMPLE_HPP_\n#ifdef WITH_RIVE_EDITOR\neditor();\n#else\nruntime();\n#endif\n#ifndef WITH_RIVE_EDITOR\nRIVE_EDITOR_CHANGING(key,\n &old, &new);\nRIVE_EDITOR_CHANGED(valueChanged());\n#endif\nRIVE_EDITOR_COPY(object);\n#endif\n";
    assert_eq!(
        cpp_trimmed_lines(&cpp_runtime_source(source)),
        vec!["runtime();", "valueChanged();"]
    );
}

fn reference_runtime_dir() -> PathBuf {
    std::env::var_os("RIVE_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/Users/levi/dev/oss/rive-runtime"))
}

/// The definitions upstream's generated C++ has: every one but Nuxie's own
/// (defs/nuxie/), the same rule generated_schema.rs applies, which
/// `nuxie_definitions_stay_out_of_the_cpp_registry` pins and checks.
fn upstream_definitions() -> impl Iterator<Item = &'static nux_schema::Definition> {
    DEFINITIONS
        .iter()
        .filter(|definition| is_upstream_definition(definition))
}

fn is_upstream_definition(definition: &nux_schema::Definition) -> bool {
    !definition.file.starts_with("nuxie/")
}

/// Whether upstream's generated C++ has `property`: every property of an
/// upstream definition but the fork-band ones a Nuxie `augments` file adds
/// (StateTransition.isHold, TextValueRun.pressable, and
/// ArtboardComponentList.rowArtboardId and isPageRows), which
/// `nuxie_augmentations_stay_out_of_the_cpp_registry` pins and checks.
fn is_upstream_property(definition: &nux_schema::Definition, property: &Property) -> bool {
    is_upstream_definition(definition) && property.key.int < 60000
}

/// An upstream definition's properties that upstream's generated C++ has.
fn upstream_properties(
    definition: &'static nux_schema::Definition,
) -> impl Iterator<Item = &'static Property> {
    definition
        .properties
        .iter()
        .filter(move |property| is_upstream_property(definition, property))
}

/// Whether `property` is a member of its C++ class itself: a stored field
/// outside upstream's lazy sidecars (rive-runtime 3fc5a3360), which the
/// runtime build keeps in `<Type><Group>Sidecar`, held as
/// `Sidecar<...> m_<group>` and allocated on its first write.
fn stored_class_member(property: &Property) -> bool {
    property.stores_field && property.sidecar.is_none()
}

/// A definition's sidecar groups and their properties, in file order.
fn sidecar_groups(
    definition: &nux_schema::Definition,
) -> BTreeMap<&'static str, Vec<&'static Property>> {
    let mut groups = BTreeMap::<&'static str, Vec<&'static Property>>::new();
    for property in definition.properties {
        if let Some(group) = property.sidecar {
            groups.entry(group).or_default().push(property);
        }
    }
    groups
}

/// The C++ sidecar struct of a definition's group: `cornerRadius` on
/// Rectangle is `RectangleCornerRadiusSidecar`.
fn sidecar_struct_name(definition_name: &str, group: &str) -> String {
    let mut chars = group.chars();
    let first = chars
        .next()
        .map(|c| c.to_ascii_uppercase())
        .into_iter()
        .collect::<String>();
    format!("{definition_name}{first}{}Sidecar", chars.as_str())
}

/// A sidecar struct's members and their initializers, from the header's
/// runtime branches.
fn cpp_sidecar_members(header: &Path, struct_name: &str) -> BTreeMap<String, String> {
    let source = read_cpp_runtime_source(header)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", header.display()));
    let declaration = format!("struct {struct_name}\n");
    let start = source
        .find(&declaration)
        .unwrap_or_else(|| panic!("missing {struct_name} in {}", header.display()));
    let body = &source[start + declaration.len()..];
    let open = body.find('{').expect("sidecar struct body");
    let close = body.find("};").expect("terminated sidecar struct");
    body[open + 1..close]
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (declaration, value) = line
                .strip_suffix(';')
                .and_then(|line| line.split_once(" = "))
                .unwrap_or_else(|| panic!("{struct_name} member without initializer: {line}"));
            let name = declaration
                .split_whitespace()
                .last()
                .expect("sidecar member name");
            (name.to_owned(), value.to_owned())
        })
        .collect()
}

fn property_owners() -> impl Iterator<Item = (&'static str, &'static str, Vec<&'static Property>)> {
    upstream_definitions()
        .map(|definition| {
            (
                definition.name,
                definition.file,
                upstream_properties(definition).collect(),
            )
        })
        .chain(
            RUNTIME_MIXINS
                .iter()
                .map(|mixin| (mixin.name, mixin.file, mixin.properties.iter().collect())),
        )
}

/// Nuxie's own definitions (defs/nuxie/) have no upstream C++, so the
/// header comparison covers upstream definitions only. The Nuxie set is
/// pinned here, and none of its type or property keys may appear in
/// upstream's generated C++: an upstream addition on one of them fails here.
#[test]
fn nuxie_definitions_stay_out_of_the_cpp_registry() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    let nuxie = DEFINITIONS
        .iter()
        .filter(|definition| !is_upstream_definition(definition))
        .collect::<Vec<_>>();
    let pinned = nuxie
        .iter()
        .map(|definition| (definition.name, definition.type_key.int))
        .collect::<Vec<_>>();
    eprintln!("Nuxie definitions outside the C++ header comparison: {pinned:?}");
    assert_eq!(
        pinned,
        [
            ("VideoAsset", 60000),
            ("Video", 60001),
            ("TextStyleDecoration", 60002),
            ("KeyedRowArtboard", 60003),
            ("SpringInterpolator", 60004),
            ("PropertyTransition", 60005),
            ("AnimationFollow", 60006),
            ("DragSource", 60007),
            ("ScriptInputImage", 60008),
            ("ScriptInputVideo", 60009),
            ("KeyFrameHaptic", 60010),
            ("LayoutCssStyle", 61000),
            ("BoxBorder", 61001),
            ("BoxGradient", 61002),
            ("BoxShadow", 61003),
            ("BoxPaint", 61004),
            ("TextStyleCssText", 61005),
            ("BoxFilter", 61006),
            ("LiveStep", 62001),
            ("LiveStepUnit", 62002),
            ("LiveFlight", 62003),
            ("ShaderDrawable", 63000),
            ("ShaderEffect", 63001),
            ("ShaderPaint", 63002),
            ("ShaderInputFloat", 63003),
            ("ShaderInputVec2", 63004),
            ("ShaderInputVec3", 63005),
            ("ShaderInputVec4", 63006),
            ("ShaderInputColor", 63007),
            ("ShaderInputBool", 63008),
            ("ShaderInputInt", 63009),
            ("ShaderInputImage", 63010),
            ("ShaderInputVideo", 63011),
            ("ShaderPass", 63012),
            ("Model3dAsset", 63013),
            ("Model3d", 63014),
            ("Scene3d", 63100),
            ("Scene3dEventSlot", 63101),
            ("ScriptInputModel3d", 63102),
            ("ScriptInputMaterial3d", 63103),
        ]
    );

    let constants = parse_generated_class_constants(&runtime_dir);
    let cpp_keys = |suffix: &str| {
        constants
            .iter()
            .filter(|(name, _)| name.ends_with(suffix))
            .map(|(_, key)| *key)
            .collect::<BTreeSet<_>>()
    };
    let (type_keys, property_keys) = (cpp_keys("::typeKey"), cpp_keys("PropertyKey"));
    for definition in nuxie {
        assert!(
            !type_keys.contains(&definition.type_key.int),
            "{} type key {} is also upstream's",
            definition.name,
            definition.type_key.int
        );
        for property in definition.properties {
            assert!(
                !property_keys.contains(&property.key.int),
                "{}.{} key {} is also upstream's",
                definition.name,
                property.name,
                property.key.int
            );
        }
    }
}

/// Properties a Nuxie `augments` file adds to an upstream definition sit in
/// the fork band (60000-65535) and have no upstream C++, so the header
/// comparisons leave them out. The augmented set is pinned here, and none of
/// its keys may appear among upstream's generated property keys: an upstream
/// addition on one of them fails here.
#[test]
fn nuxie_augmentations_stay_out_of_the_cpp_registry() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    let augmented = upstream_definitions()
        .flat_map(|definition| {
            definition
                .properties
                .iter()
                .filter(move |property| !is_upstream_property(definition, property))
                .map(move |property| (definition.name, property))
        })
        .collect::<Vec<_>>();
    let pinned = augmented
        .iter()
        .map(|(owner, property)| (*owner, property.name, property.key.int))
        .collect::<Vec<_>>();
    eprintln!("Nuxie augmentations outside the C++ header comparison: {pinned:?}");
    assert_eq!(
        pinned,
        [
            ("StateMachineLayer", "blendMode", 60052),
            ("StateMachineLayer", "mixValue", 60053),
            ("StateMachineLayer", "mixInputId", 60054),
            ("StateTransition", "isHold", 60023),
            ("TextValueRun", "pressable", 60050),
            ("ArtboardComponentList", "rowArtboardId", 60024),
            ("ArtboardComponentList", "isPageRows", 60026),
        ]
    );

    let property_keys = parse_generated_class_constants(&runtime_dir)
        .into_iter()
        .filter(|(name, _)| name.ends_with("PropertyKey"))
        .map(|(_, key)| key)
        .collect::<BTreeSet<_>>();
    for (owner, property) in augmented {
        assert!(
            !property_keys.contains(&property.key.int),
            "{owner}.{} key {} is also upstream's",
            property.name,
            property.key.int
        );
        for alternate in property.alternates {
            assert!(
                !property_keys.contains(&alternate.int),
                "{owner}.{} alternate key {} is also upstream's",
                alternate.name,
                alternate.int
            );
        }
    }
}

/// Upstream stores rarely-set properties in lazy sidecars (rive-runtime
/// 3fc5a3360), and the defs carry each property's group. They are pinned
/// so that a new or changed group is a reviewed change.
#[test]
fn upstream_sidecar_groups_are_pinned() {
    let mut groups = upstream_definitions()
        .flat_map(|definition| {
            sidecar_groups(definition)
                .into_iter()
                .map(move |(group, properties)| (definition.name, group, properties.len()))
        })
        .collect::<Vec<_>>();
    groups.sort();
    eprintln!("upstream sidecar groups: {groups:?}");
    assert_eq!(
        groups,
        [
            ("Component", "name", 1),
            ("LayoutComponentStyle", "absolutePosition", 8),
            ("LayoutComponentStyle", "border", 8),
            ("LayoutComponentStyle", "cornerRadius", 5),
            ("LayoutSizingStyle", "minMaxSizing", 9),
            ("Rectangle", "cornerRadius", 5),
        ]
    );
    assert_eq!(groups.iter().map(|(_, _, count)| count).sum::<usize>(), 36);
}

#[test]
fn generated_rust_schema_matches_cpp_type_keys() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    for definition in upstream_definitions() {
        let header = cpp_header_for(&runtime_dir, definition.file);
        let constants = parse_u16_constants(&header);

        assert_eq!(
            constants.get("typeKey").copied(),
            Some(definition.type_key.int),
            "{} typeKey in {}",
            definition.name,
            header.display()
        );
    }
}

#[test]
fn generated_rust_runtime_mixins_match_cpp_interfaces_and_consumers() {
    let runtime_dir = reference_runtime_dir();
    let constants = parse_generated_class_constants(&runtime_dir);

    for mixin in RUNTIME_MIXINS {
        let header = cpp_header_for(&runtime_dir, mixin.file);
        let source = read_cpp_runtime_source(&header)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", header.display()));
        assert!(
            source
                .lines()
                .any(|line| line.trim() == format!("class {}Base", mixin.name)),
            "{} is a standalone runtime interface in {}",
            mixin.name,
            header.display(),
        );
        assert!(
            !parse_u16_constants(&header).contains_key("typeKey"),
            "{} must not acquire a serialized Core type key",
            mixin.name,
        );
        assert!(nux_schema::definition_by_name(mixin.name).is_none());
        assert!(parse_cpp_member_initializers(&header).is_empty());
        assert!(!cpp_header_declares_clone(&header));
        assert!(!source.contains("bool deserialize("));
        assert!(!source.contains("bool isTypeOf("));
        for property in mixin.properties {
            assert!(
                !property.stores_field,
                "{}.{} stores no field",
                mixin.name, property.name
            );
            assert!(
                !property.deserializes,
                "{}.{} does not deserialize",
                mixin.name, property.name
            );
        }

        let cpp_consumers = parse_cpp_runtime_mixin_consumers(&runtime_dir, mixin, &constants);
        let rust_consumers = upstream_definitions()
            .filter(|definition| {
                definition
                    .runtime_mixins()
                    .iter()
                    .any(|value| value.name == mixin.name)
            })
            .map(|definition| definition.type_key.int)
            .collect::<BTreeSet<_>>();
        assert_eq!(
            rust_consumers, cpp_consumers,
            "{} exact from() consumers",
            mixin.name
        );
        for definition in upstream_definitions() {
            let consumer_header = cpp_header_for(&runtime_dir, definition.file);
            let consumer_source = read_cpp_runtime_source(&consumer_header).unwrap_or_else(|err| {
                panic!("failed to read {}: {err}", consumer_header.display())
            });
            assert_eq!(
                consumer_source.contains(&format!("public {}Base", mixin.name)),
                cpp_consumers.contains(&definition.type_key.int),
                "{} C++ mixin inheritance for {}",
                definition.name,
                mixin.name,
            );
            assert!(
                !definition.is_a(mixin.name),
                "runtime mixin is not Core ancestry"
            );
        }
    }
}

#[test]
fn generated_rust_schema_matches_cpp_property_keys() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    for (owner, file, properties) in property_owners() {
        let header = cpp_header_for(&runtime_dir, file);
        let constants = parse_u16_constants(&header);

        for property in properties {
            let cpp_name = format!("{}PropertyKey", property.name);
            assert_eq!(
                constants.get(&cpp_name).copied(),
                Some(property.key.int),
                "{}.{} property key in {}",
                owner,
                property.name,
                header.display()
            );

            for alternate in property.alternates {
                let cpp_name = format!("{}PropertyKey", alternate.name);
                assert_eq!(
                    constants.get(&cpp_name).copied(),
                    Some(alternate.int),
                    "{}.{} alternate property key in {}",
                    owner,
                    alternate.name,
                    header.display()
                );
            }
        }
    }
}

#[test]
fn generated_rust_schema_matches_cpp_stored_field_members() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    for definition in upstream_definitions() {
        let header = cpp_header_for(&runtime_dir, definition.file);
        let cpp_members = parse_cpp_member_initializers(&header)
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>();
        let rust_members = upstream_properties(definition)
            .filter(|property| stored_class_member(property))
            .map(|property| cpp_member_name(property.name))
            .collect::<BTreeSet<_>>();

        assert_eq!(
            rust_members,
            cpp_members,
            "{} stored field members in {}",
            definition.name,
            header.display()
        );

        for property in upstream_properties(definition) {
            assert_eq!(
                cpp_members.contains(&cpp_member_name(property.name)),
                stored_class_member(property),
                "{}.{} stores_field as a class member",
                definition.name,
                property.name
            );
        }

        // Each sidecar group is one struct holding exactly its properties.
        let source = read_cpp_runtime_source(&header)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", header.display()));
        for (group, properties) in sidecar_groups(definition) {
            let struct_name = sidecar_struct_name(definition.name, group);
            assert!(
                source.contains(&format!("Sidecar<{struct_name}> m_{group};")),
                "{} holds no Sidecar<{struct_name}> m_{group} in {}",
                definition.name,
                header.display()
            );
            for property in &properties {
                assert!(
                    property.stores_field,
                    "{}.{} is in sidecar {group} but stores no field",
                    definition.name, property.name
                );
            }
            assert_eq!(
                properties
                    .iter()
                    .map(|property| property.name.to_owned())
                    .collect::<BTreeSet<_>>(),
                cpp_sidecar_members(&header, &struct_name)
                    .into_keys()
                    .collect::<BTreeSet<_>>(),
                "{struct_name} members in {}",
                header.display()
            );
        }
    }
}

#[test]
fn generated_rust_schema_matches_cpp_stored_field_initializers() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    for definition in upstream_definitions() {
        let header = cpp_header_for(&runtime_dir, definition.file);
        let initializers = parse_cpp_member_initializers(&header);

        for property in upstream_properties(definition) {
            let Some(rust_initializer) = property.stored_field_initializer() else {
                continue;
            };

            // A sidecar property's initializer is its sidecar struct member's.
            if let Some(group) = property.sidecar {
                let struct_name = sidecar_struct_name(definition.name, group);
                let members = cpp_sidecar_members(&header, &struct_name);
                let cpp_value = members.get(property.name).unwrap_or_else(|| {
                    panic!(
                        "{}.{} missing {struct_name} initializer in {}",
                        definition.name,
                        property.name,
                        header.display()
                    )
                });
                assert_eq!(
                    rust_initializer,
                    parse_cpp_stored_field_initializer(
                        property.runtime_type,
                        cpp_value,
                        &format!("{}.{}", definition.name, property.name),
                    ),
                    "{}.{} sidecar initializer",
                    definition.name,
                    property.name
                );
                continue;
            }

            let member = cpp_member_name(property.name);
            let cpp_value = initializers.get(&member).unwrap_or_else(|| {
                panic!(
                    "{}.{} missing C++ member initializer m_{} in {}",
                    definition.name,
                    property.name,
                    member,
                    header.display()
                )
            });

            assert_eq!(
                rust_initializer,
                parse_cpp_stored_field_initializer(
                    property.runtime_type,
                    cpp_value,
                    &format!("{}.{}", definition.name, property.name),
                ),
                "{}.{} stored-field initializer",
                definition.name,
                property.name
            );
        }
    }
}

#[test]
fn generated_rust_schema_matches_cpp_value_setters() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    for definition in upstream_definitions() {
        let header = cpp_header_for(&runtime_dir, definition.file);
        let cpp_notified_properties = cpp_notified_property_names(&header);
        let rust_setter_properties = upstream_properties(definition)
            .filter(|property| property.cpp_generates_value_setter_body())
            .map(|property| property.name.to_owned())
            .collect::<BTreeSet<_>>();

        for property_name in &cpp_notified_properties {
            assert!(
                rust_setter_properties.contains(property_name),
                "{} notifyPropertyChanged call for property without generated setter body: {} in {}",
                definition.name,
                property_name,
                header.display()
            );
        }

        let cpp_changed_hooks = cpp_changed_hook_names(&header);

        for property in upstream_properties(definition) {
            assert_eq!(
                cpp_changed_hooks.contains(property.name),
                property.cpp_generates_changed_hook(),
                "{}.{} generated Changed hook in {}",
                definition.name,
                property.name,
                header.display()
            );

            let setter_body = cpp_property_setter_body(&header, property.name);
            assert_eq!(
                setter_body.is_some(),
                property.cpp_generates_value_setter_body()
                    || cpp_has_stored_bool_bitmask(property)
                    || cpp_has_stored_field_bitmask(property),
                "{}.{} generated setter body presence in {}",
                definition.name,
                property.name,
                header.display()
            );

            let Some(setter_body) = setter_body else {
                continue;
            };
            let actual = cpp_trimmed_lines(&setter_body);

            if cpp_has_stored_bool_bitmask(property) {
                let mask = property.bitmask_passthrough.unwrap();
                let member = cpp_member_name(mask.target);
                let bitmask = format!("{}Bitmask", property.name);
                let changed = if property_owners().any(|(_, _, properties)| {
                    properties.iter().any(|target| {
                        target.name == mask.target && target.cpp_generates_changed_hook()
                    })
                }) {
                    format!("{}Changed();", mask.target)
                } else {
                    String::new()
                };
                let expected = format!(
                    "const bool prev = (m_{member} & {bitmask}) != 0; \
                     if (prev == value) {{ return; }} \
                     m_{member} = value ? (m_{member} | {bitmask}) : (m_{member} & ~{bitmask}); \
                     {changed} notifyPropertyChanged({target}PropertyKey);",
                    target = mask.target,
                );
                assert_eq!(
                    cpp_normalize_whitespace(&setter_body),
                    cpp_normalize_whitespace(&expected),
                    "{}.{} bool bitmask setter in {}",
                    definition.name,
                    property.name,
                    header.display()
                );
                continue;
            }

            if cpp_has_stored_field_bitmask(property) {
                let mask = property.bitmask_passthrough.unwrap();
                let member = cpp_member_name(mask.target);
                let field = cpp_bitmask_field_type(property);
                let changed = if property_owners().any(|(_, _, properties)| {
                    properties.iter().any(|target| {
                        target.name == mask.target && target.cpp_generates_changed_hook()
                    })
                }) {
                    format!("{}Changed();", mask.target)
                } else {
                    String::new()
                };
                let expected = format!(
                    "const {field} prev = (m_{member} & {name}FieldMask) >> {name}BitOffset; \
                     if (prev == value) {{ return; }} \
                     m_{member} = (m_{member} & ~{name}FieldMask) | ((value << {name}BitOffset) & {name}FieldMask); \
                     {changed} notifyPropertyChanged({target}PropertyKey);",
                    name = property.name,
                    target = mask.target,
                );
                assert_eq!(
                    cpp_normalize_whitespace(&setter_body),
                    cpp_normalize_whitespace(&expected),
                    "{}.{} bitmask field setter in {}",
                    definition.name,
                    property.name,
                    header.display()
                );
                continue;
            }

            if property.cpp_setter_uses_passthrough() {
                assert_cpp_passthrough_setter_body(
                    &actual,
                    property.name,
                    property.cpp_generates_changed_hook(),
                    definition.name,
                    &header,
                );
            } else {
                assert!(
                    property.cpp_setter_uses_stored_field(),
                    "{}.{} generated setter body is neither stored-field nor passthrough in {}",
                    definition.name,
                    property.name,
                    header.display()
                );
                if let Some(group) = property.sidecar {
                    assert_cpp_sidecar_setter_body(
                        &actual,
                        property.name,
                        group,
                        property.cpp_generates_changed_hook(),
                        definition.name,
                        &header,
                    );
                } else {
                    assert_cpp_stored_field_setter_body(
                        &actual,
                        property.name,
                        &cpp_member_name(property.name),
                        property.cpp_generates_changed_hook(),
                        definition.name,
                        &header,
                    );
                }
            }
        }
    }
}

#[test]
fn generated_rust_schema_matches_cpp_value_getters() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    for definition in upstream_definitions() {
        let header = cpp_header_for(&runtime_dir, definition.file);

        for property in upstream_properties(definition) {
            let getter = cpp_property_getter(&header, property.name);
            assert_eq!(
                getter.is_some(),
                property.cpp_generates_stored_field_getter_body()
                    || property.cpp_generates_passthrough_getter_declaration()
                    || cpp_has_stored_bool_bitmask(property)
                    || cpp_has_stored_field_bitmask(property),
                "{}.{} generated getter presence in {}",
                definition.name,
                property.name,
                header.display()
            );

            let Some(getter) = getter else {
                continue;
            };

            if cpp_has_stored_bool_bitmask(property) {
                let CppGetter::Body { signature, body } = &getter else {
                    panic!(
                        "{}.{} bool bitmask getter has no body",
                        definition.name, property.name
                    );
                };
                assert_eq!(signature, &format!("inline bool {}() const", property.name));
                assert_eq!(
                    body,
                    &vec![format!(
                        "return (m_{} & {}Bitmask) != 0;",
                        cpp_member_name(property.bitmask_passthrough.unwrap().target),
                        property.name
                    )]
                );
                continue;
            }

            if cpp_has_stored_field_bitmask(property) {
                let CppGetter::Body { signature, body } = &getter else {
                    panic!(
                        "{}.{} bitmask field getter has no body",
                        definition.name, property.name
                    );
                };
                assert_eq!(
                    signature,
                    &format!(
                        "inline {} {}() const",
                        cpp_bitmask_field_type(property),
                        property.name
                    )
                );
                assert_eq!(
                    cpp_normalize_whitespace(&body.join(" ")),
                    cpp_normalize_whitespace(&format!(
                        "return (m_{} & {name}FieldMask) >> {name}BitOffset;",
                        cpp_member_name(property.bitmask_passthrough.unwrap().target),
                        name = property.name
                    )),
                    "{}.{} bitmask field getter in {}",
                    definition.name,
                    property.name,
                    header.display()
                );
                continue;
            }

            if property.cpp_generates_passthrough_getter_declaration() {
                assert_cpp_passthrough_getter_declaration(
                    &getter,
                    property.name,
                    definition.name,
                    &header,
                );
            } else {
                assert!(
                    property.cpp_generates_stored_field_getter_body(),
                    "{}.{} generated getter is neither stored-field nor passthrough in {}",
                    definition.name,
                    property.name,
                    header.display()
                );
                let expected_body = match property.sidecar {
                    Some(group) => {
                        let struct_name = sidecar_struct_name(definition.name, group);
                        let initial = cpp_sidecar_members(&header, &struct_name)
                            .remove(property.name)
                            .unwrap_or_else(|| panic!("{struct_name} lacks {}", property.name));
                        let lookup = format!("auto* sidecar = m_{group}.get();");
                        if matches!(property.runtime_type, FieldKind::String) {
                            vec![
                                format!("static const std::string defaultValue = {initial};"),
                                lookup,
                                format!(
                                    "return sidecar != nullptr ? sidecar->{} : defaultValue;",
                                    property.name
                                ),
                            ]
                        } else {
                            vec![
                                lookup,
                                format!(
                                    "return sidecar != nullptr ? sidecar->{} : {initial};",
                                    property.name
                                ),
                            ]
                        }
                    }
                    None => vec![format!("return m_{};", cpp_member_name(property.name))],
                };
                assert_cpp_stored_field_getter_body(
                    &getter,
                    property.name,
                    &expected_body,
                    property.virtual_ || property.pure_virtual,
                    property.override_get
                        || definition.runtime_mixins().iter().any(|mixin| {
                            mixin.properties.iter().any(|mixin_property| {
                                mixin_property.bitmask_passthrough.is_some_and(|mask| {
                                    mask.host_provided && mask.target == property.name
                                })
                            })
                        }),
                    definition.name,
                    &header,
                );
            }
        }
    }
}

#[test]
fn generated_rust_schema_matches_cpp_property_declarations() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    for definition in upstream_definitions() {
        let header = cpp_header_for(&runtime_dir, definition.file);
        let declarations = cpp_zero_declarations(&header);

        for property in upstream_properties(definition) {
            let value_declaration = cpp_zero_declaration(&declarations, property.name);
            assert_eq!(
                value_declaration.is_some(),
                property.cpp_generates_pure_virtual_value_setter_declaration(),
                "{}.{} pure-virtual value setter declaration in {}",
                definition.name,
                property.name,
                header.display()
            );
            if let Some(declaration) = value_declaration {
                assert_cpp_value_setter_declaration(
                    &declaration,
                    property.name,
                    property.override_set,
                    definition.name,
                    &header,
                );
            }

            let member = cpp_member_name(property.name);
            let decode_declaration =
                cpp_zero_declaration(&declarations, &format!("decode{member}"));
            assert_eq!(
                decode_declaration.is_some(),
                property.cpp_generates_encoded_decode_hook(),
                "{}.{} encoded decode declaration in {}",
                definition.name,
                property.name,
                header.display()
            );
            if let Some(declaration) = decode_declaration {
                assert_cpp_encoded_decode_declaration(
                    &declaration,
                    &member,
                    property.override_set,
                    definition.name,
                    property.name,
                    &header,
                );
            }

            let copy_declaration = cpp_zero_declaration(&declarations, &format!("copy{member}"));
            assert_eq!(
                copy_declaration.is_some(),
                property.cpp_generates_encoded_copy_hook(),
                "{}.{} encoded copy declaration in {}",
                definition.name,
                property.name,
                header.display()
            );
            if let Some(declaration) = copy_declaration {
                assert_cpp_encoded_copy_declaration(
                    &declaration,
                    &member,
                    property.override_set,
                    definition.name,
                    property.name,
                    &header,
                );
            }
        }
    }
}

#[test]
fn generated_rust_schema_matches_cpp_bitmask_passthrough_constants() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    for (owner, file, properties) in property_owners() {
        let header = cpp_header_for(&runtime_dir, file);
        let constants = parse_u32_constants(&header);

        for property in properties {
            let bitmask_name = format!("{}Bitmask", property.name);
            assert_eq!(
                constants.get(&bitmask_name).copied(),
                property.cpp_bitmask_passthrough_bitmask_constant(),
                "{}.{} generated bitmask passthrough bitmask constant in {}",
                owner,
                property.name,
                header.display()
            );

            let bit_offset_name = format!("{}BitOffset", property.name);
            assert_eq!(
                constants.get(&bit_offset_name).copied(),
                property.cpp_bitmask_passthrough_bit_offset_constant(),
                "{}.{} generated bitmask passthrough bit offset constant in {}",
                owner,
                property.name,
                header.display()
            );

            let field_mask_name = format!("{}FieldMask", property.name);
            assert_eq!(
                constants.get(&field_mask_name).copied(),
                property.cpp_bitmask_passthrough_field_mask_constant(),
                "{}.{} generated bitmask passthrough field mask constant in {}",
                owner,
                property.name,
                header.display()
            );
        }
    }
}

#[test]
fn generated_rust_schema_matches_cpp_core_registry_property_field_ids() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    let constants = parse_generated_class_constants(&runtime_dir);
    let cpp_field_ids = parse_cpp_core_registry_property_field_ids(&runtime_dir, &constants);

    for (key, cpp_kind) in &cpp_field_ids {
        assert_eq!(
            core_registry_field_kind_by_property_key(*key),
            Some(*cpp_kind),
            "property key {key} CoreRegistry::propertyFieldId kind"
        );
    }

    for (owner, _, properties) in property_owners() {
        for property in properties {
            let expected = CoreRegistryFieldKind::from_property(property);
            assert_eq!(
                cpp_field_ids.get(&property.key.int).copied(),
                expected,
                "{}.{} propertyFieldId entry",
                owner,
                property.name
            );

            for alternate in property.alternates {
                assert_eq!(
                    cpp_field_ids.get(&alternate.int).copied(),
                    expected,
                    "{}.{} alternate propertyFieldId entry",
                    owner,
                    alternate.name
                );
            }
        }
    }
}

#[test]
fn generated_rust_schema_matches_cpp_core_registry_setter_families() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    let constants = parse_generated_class_constants(&runtime_dir);
    let cpp_setters = parse_cpp_core_registry_setter_field_kinds(&runtime_dir, &constants);

    for (key, cpp_kind) in &cpp_setters {
        assert_eq!(
            core_registry_setter_field_kind_by_property_key(*key),
            Some(*cpp_kind),
            "property key {key} CoreRegistry setter kind"
        );
    }

    for (owner, _, properties) in property_owners() {
        for property in properties {
            let expected = core_registry_setter_field_kind_by_property_key(property.key.int);
            assert_eq!(
                cpp_setters.get(&property.key.int).copied(),
                expected,
                "{}.{} setter entry",
                owner,
                property.name
            );

            for alternate in property.alternates {
                assert_eq!(
                    cpp_setters.get(&alternate.int).copied(),
                    expected,
                    "{}.{} alternate setter entry",
                    owner,
                    alternate.name
                );
            }
        }
    }
}

#[test]
fn generated_rust_schema_matches_cpp_core_registry_getter_families() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    let constants = parse_generated_class_constants(&runtime_dir);
    let cpp_getters = parse_cpp_core_registry_getter_field_kinds(&runtime_dir, &constants);

    for (key, cpp_kind) in &cpp_getters {
        assert_eq!(
            core_registry_getter_field_kind_by_property_key(*key),
            Some(*cpp_kind),
            "property key {key} CoreRegistry getter kind"
        );
    }

    for (owner, _, properties) in property_owners() {
        for property in properties {
            let expected = core_registry_getter_field_kind_by_property_key(property.key.int);
            assert_eq!(
                cpp_getters.get(&property.key.int).copied(),
                expected,
                "{}.{} getter entry",
                owner,
                property.name
            );

            for alternate in property.alternates {
                assert_eq!(
                    cpp_getters.get(&alternate.int).copied(),
                    expected,
                    "{}.{} alternate getter entry",
                    owner,
                    alternate.name
                );
            }
        }
    }
}

#[test]
fn generated_rust_schema_matches_cpp_core_registry_callbacks() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    let constants = parse_generated_class_constants(&runtime_dir);
    let cpp_callback_keys =
        parse_cpp_core_registry_callback_property_keys(&runtime_dir, &constants);

    for key in &cpp_callback_keys {
        assert!(
            is_callback_property_key(*key),
            "property key {key} CoreRegistry::isCallback entry"
        );
    }

    for (owner, _, properties) in property_owners() {
        for property in properties {
            let expected = property.runtime_type == FieldKind::Callback;
            assert_eq!(
                cpp_callback_keys.contains(&property.key.int),
                expected,
                "{}.{} isCallback entry",
                owner,
                property.name
            );

            for alternate in property.alternates {
                assert!(
                    !cpp_callback_keys.contains(&alternate.int),
                    "{}.{} alternate key unexpectedly appears in CoreRegistry::isCallback",
                    owner,
                    alternate.name
                );
            }
        }
    }
}

#[test]
fn generated_rust_schema_matches_cpp_core_registry_object_supports_property() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    let constants = parse_generated_class_constants(&runtime_dir);
    let cpp_supports = parse_cpp_core_registry_object_supports_property(&runtime_dir, &constants);
    let cpp_mixin_consumers = RUNTIME_MIXINS
        .iter()
        .map(|mixin| {
            (
                format!("{}Base", mixin.name),
                parse_cpp_runtime_mixin_consumers(&runtime_dir, mixin, &constants),
            )
        })
        .collect::<BTreeMap<_, _>>();

    for (property_key, owner) in &cpp_supports {
        for definition in DEFINITIONS {
            let expected = match owner {
                CppPropertyOwner::Core(owner_class) => {
                    let owner = owner_class.strip_suffix("Base").unwrap_or(owner_class);
                    definition.name == owner
                        || definition.ancestors.iter().any(|name| *name == owner)
                }
                CppPropertyOwner::Mixin(owner_class) => cpp_mixin_consumers
                    .get(owner_class)
                    .unwrap_or_else(|| panic!("missing runtime mixin {owner_class}"))
                    .contains(&definition.type_key.int),
            };
            assert_eq!(
                object_supports_property(definition.type_key.int, *property_key),
                expected,
                "{} support for property key {property_key} owned by {owner:?}",
                definition.name
            );
        }
    }

    for (owner, _, properties) in property_owners() {
        for property in properties {
            assert_eq!(
                cpp_supports.contains_key(&property.key.int),
                !property.encoded,
                "{}.{} objectSupportsProperty entry",
                owner,
                property.name
            );

            for alternate in property.alternates {
                assert_eq!(
                    cpp_supports.contains_key(&alternate.int),
                    !property.encoded,
                    "{}.{} alternate objectSupportsProperty entry",
                    owner,
                    alternate.name
                );
            }
        }
    }
}

#[test]
fn generated_rust_schema_matches_cpp_deserialize_switches() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    for definition in upstream_definitions() {
        let header = cpp_header_for(&runtime_dir, definition.file);
        let constants = parse_u16_constants(&header);
        let cpp_deserialized_keys = parse_cpp_deserialize_property_keys(&header, &constants);

        for property in upstream_properties(definition) {
            assert_eq!(
                cpp_deserialized_keys.contains(&property.key.int),
                property.deserializes,
                "{}.{} deserialize switch entry in {}",
                definition.name,
                property.name,
                header.display()
            );

            for alternate in property.alternates {
                assert!(
                    !cpp_deserialized_keys.contains(&alternate.int),
                    "{}.{} alternate key unexpectedly deserializes in {}",
                    definition.name,
                    alternate.name,
                    header.display()
                );
            }
        }

        for key in cpp_deserialized_keys {
            assert!(
                upstream_properties(definition).any(|property| property.key.int == key),
                "{} deserialize switch contains key {key} missing from Rust schema",
                definition.name
            );
        }
    }
}

#[test]
fn generated_rust_schema_matches_cpp_shared_type_tree() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    let parents = parse_cpp_parent_type_keys(&runtime_dir);
    for definition in upstream_definitions() {
        let header = cpp_header_for(&runtime_dir, definition.file);
        let source = read_cpp_runtime_source(&header).unwrap();
        assert!(
            !source.contains("bool isTypeOf("),
            "per-class type switch survived"
        );
        let mut cpp_type_keys = BTreeSet::from([definition.type_key.int]);
        let mut current = definition.type_key.int;
        loop {
            current = *parents
                .get(current as usize)
                .expect("parent table covers type");
            if current == 0 {
                break;
            }
            assert!(
                cpp_type_keys.insert(current),
                "cycle in generated type tree"
            );
        }
        let expected_type_keys = std::iter::once(definition.type_key.int)
            .chain(definition.ancestors.iter().map(|ancestor| {
                DEFINITIONS
                    .iter()
                    .find(|definition| definition.name == *ancestor)
                    .unwrap_or_else(|| panic!("missing ancestor definition {ancestor}"))
                    .type_key
                    .int
            }))
            .collect::<BTreeSet<_>>();

        assert_eq!(
            cpp_type_keys,
            expected_type_keys,
            "{} shared isTypeOf ancestry in {}",
            definition.name,
            header.display()
        );
    }
}

#[test]
fn generated_rust_schema_matches_cpp_make_core_instance_registry() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    let constants = parse_generated_class_constants(&runtime_dir);
    let constructible_type_keys = parse_cpp_make_core_instance_type_keys(&runtime_dir, &constants);

    for definition in upstream_definitions() {
        assert_eq!(
            constructible_type_keys.contains(&definition.type_key.int),
            !definition.abstract_,
            "{} constructible in CoreRegistry::makeCoreInstance",
            definition.name
        );
        assert_eq!(
            definition.cloneable, !definition.abstract_,
            "{} cloneable follows constructibility for now",
            definition.name
        );
    }

    for key in constructible_type_keys {
        assert!(
            DEFINITIONS
                .iter()
                .any(|definition| definition.type_key.int == key),
            "CoreRegistry::makeCoreInstance contains type key {key} missing from Rust schema"
        );
    }
}

#[test]
fn generated_rust_schema_matches_cpp_clone_declarations() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    for definition in upstream_definitions() {
        let header = cpp_header_for(&runtime_dir, definition.file);
        let cpp_cloneable = cpp_header_declares_clone(&header);

        assert_eq!(
            definition.cloneable,
            cpp_cloneable,
            "{} clone declaration in {}",
            definition.name,
            header.display()
        );
    }
}

#[test]
fn generated_rust_schema_matches_cpp_clone_implementations() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    for definition in upstream_definitions() {
        let source = cpp_generated_source_for(&runtime_dir, definition.file);
        if !source.exists() {
            assert!(
                !definition.cloneable,
                "{} is cloneable but generated C++ clone source is missing at {}",
                definition.name,
                source.display()
            );
            continue;
        }

        let cpp_clone_body = cpp_clone_method_body(&source, definition.name);
        if !definition.cloneable {
            assert!(
                cpp_clone_body.is_none(),
                "{} is abstract but generated C++ clone body exists in {}",
                definition.name,
                source.display()
            );
            continue;
        }

        let cpp_clone_body = cpp_clone_body.unwrap_or_else(|| {
            panic!(
                "{} is cloneable but generated C++ clone body is missing in {}",
                definition.name,
                source.display()
            )
        });

        assert_eq!(
            cpp_clone_constructed_type(&cpp_clone_body),
            Some(definition.name.to_owned()),
            "{} generated clone constructed type in {}",
            definition.name,
            source.display()
        );
        assert!(
            cpp_clone_body
                .lines()
                .any(|line| line.trim() == "cloned->copy(*this);"),
            "{} generated clone body does not copy source object in {}",
            definition.name,
            source.display()
        );
        assert!(
            cpp_clone_body
                .lines()
                .any(|line| line.trim() == "return cloned;"),
            "{} generated clone body does not return cloned object in {}",
            definition.name,
            source.display()
        );
    }
}

#[test]
fn generated_rust_schema_matches_cpp_copy_methods() {
    let runtime_dir = reference_runtime_dir();
    assert!(
        runtime_dir.exists(),
        "reference runtime not found at {}; set RIVE_RUNTIME_DIR",
        runtime_dir.display()
    );

    for definition in upstream_definitions() {
        let header = cpp_header_for(&runtime_dir, definition.file);
        // Class members copy one by one; a sidecar group copies whole.
        let rust_stored_members = upstream_properties(definition)
            .filter(|property| stored_class_member(property))
            .map(|property| cpp_member_name(property.name))
            .chain(sidecar_groups(definition).into_keys().map(str::to_owned))
            .collect::<BTreeSet<_>>();
        let rust_encoded_copy_hooks = upstream_properties(definition)
            .filter(|property| property.encoded)
            .map(|property| cpp_member_name(property.name))
            .collect::<BTreeSet<_>>();

        let Some(copy_body) = cpp_copy_method_body(&header, definition.name) else {
            assert!(
                rust_stored_members.is_empty(),
                "{} has stored members but no generated copy method in {}",
                definition.name,
                header.display()
            );
            assert!(
                rust_encoded_copy_hooks.is_empty(),
                "{} has encoded properties but no generated copy method in {}",
                definition.name,
                header.display()
            );
            continue;
        };

        let cpp_copied_members = cpp_copy_member_assignments(&copy_body);

        assert_eq!(
            cpp_copied_members,
            rust_stored_members,
            "{} copy stored members in {}",
            definition.name,
            header.display()
        );

        let cpp_encoded_copy_hooks = cpp_copy_encoded_property_hooks(&copy_body);

        assert_eq!(
            cpp_encoded_copy_hooks,
            rust_encoded_copy_hooks,
            "{} encoded property copy hooks in {}",
            definition.name,
            header.display()
        );

        let cpp_parent_copy_calls = cpp_copy_parent_calls(&copy_body);
        let rust_parent_copy_calls = definition
            .runtime_parent
            .into_iter()
            .map(str::to_owned)
            .collect::<BTreeSet<_>>();

        assert_eq!(
            cpp_parent_copy_calls,
            rust_parent_copy_calls,
            "{} parent copy call in {}",
            definition.name,
            header.display()
        );
    }
}

fn cpp_header_for(runtime_dir: &Path, definition_file: &str) -> PathBuf {
    let stem = definition_file
        .strip_suffix(".json")
        .expect("definition file has .json suffix");
    let header = runtime_dir
        .join("include/rive/generated")
        .join(format!("{stem}_base.hpp"));

    assert!(
        header.exists(),
        "generated C++ header missing for {definition_file}: {}",
        header.display()
    );

    header
}

fn cpp_generated_source_for(runtime_dir: &Path, definition_file: &str) -> PathBuf {
    let stem = definition_file
        .strip_suffix(".json")
        .expect("definition file has .json suffix");
    runtime_dir
        .join("src/generated")
        .join(format!("{stem}_base.cpp"))
}

fn cpp_copy_method_body(header: &Path, definition_name: &str) -> Option<String> {
    let source = read_cpp_runtime_source(header)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", header.display()));
    let signature = format!("void copy(const {definition_name}Base& object)");
    let signature_start = source.find(&signature)?;
    let after_signature = &source[signature_start + signature.len()..];
    let body_open_offset = after_signature.find('{').unwrap_or_else(|| {
        panic!(
            "missing copy method body for {signature} in {}",
            header.display()
        )
    });
    let body_start = signature_start + signature.len() + body_open_offset + 1;
    let mut brace_depth = 1usize;

    for (offset, ch) in source[body_start..].char_indices() {
        match ch {
            '{' => brace_depth += 1,
            '}' => {
                brace_depth -= 1;
                if brace_depth == 0 {
                    return Some(source[body_start..body_start + offset].to_owned());
                }
            }
            _ => {}
        }
    }

    panic!(
        "unterminated copy method body for {signature} in {}",
        header.display()
    );
}

fn cpp_clone_method_body(source: &Path, definition_name: &str) -> Option<String> {
    let source_text = read_cpp_runtime_source(source)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", source.display()));
    let signature = format!("Core* {definition_name}Base::clone() const");
    let signature_start = source_text.find(&signature)?;
    let after_signature = &source_text[signature_start + signature.len()..];
    let body_open_offset = after_signature.find('{').unwrap_or_else(|| {
        panic!(
            "missing clone method body for {signature} in {}",
            source.display()
        )
    });
    let body_start = signature_start + signature.len() + body_open_offset + 1;
    let mut brace_depth = 1usize;

    for (offset, ch) in source_text[body_start..].char_indices() {
        match ch {
            '{' => brace_depth += 1,
            '}' => {
                brace_depth -= 1;
                if brace_depth == 0 {
                    return Some(source_text[body_start..body_start + offset].to_owned());
                }
            }
            _ => {}
        }
    }

    panic!(
        "unterminated clone method body for {signature} in {}",
        source.display()
    );
}

fn cpp_header_declares_clone(header: &Path) -> bool {
    let source = read_cpp_runtime_source(header)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", header.display()));
    source
        .lines()
        .any(|line| line.trim() == "Core* clone() const override;")
}

fn cpp_property_setter_body(header: &Path, property_name: &str) -> Option<String> {
    let source = read_cpp_runtime_source(header)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", header.display()));
    let signature = format!("void {property_name}(");
    let signature_start = source.find(&signature)?;
    let after_signature = &source[signature_start + signature.len()..];
    let params_end_offset = after_signature.find(')').unwrap_or_else(|| {
        panic!(
            "missing setter parameter list for {signature} in {}",
            header.display()
        )
    });
    let after_params = &after_signature[params_end_offset + 1..];
    let body_open_offset = after_params.find('{')?;
    if after_params
        .find(';')
        .is_some_and(|semicolon_offset| semicolon_offset < body_open_offset)
    {
        return None;
    }

    let body_start =
        signature_start + signature.len() + params_end_offset + 1 + body_open_offset + 1;
    let mut brace_depth = 1usize;

    for (offset, ch) in source[body_start..].char_indices() {
        match ch {
            '{' => brace_depth += 1,
            '}' => {
                brace_depth -= 1;
                if brace_depth == 0 {
                    return Some(source[body_start..body_start + offset].to_owned());
                }
            }
            _ => {}
        }
    }

    panic!(
        "unterminated setter body for {signature} in {}",
        header.display()
    );
}

fn assert_cpp_stored_field_setter_body(
    actual: &[String],
    property_name: &str,
    member: &str,
    changed_hook: bool,
    definition_name: &str,
    header: &Path,
) {
    let mut prefix = vec![
        format!("if (m_{member} == value)"),
        "{".to_owned(),
        "return;".to_owned(),
        "}".to_owned(),
        format!("m_{member} = value;"),
    ];
    if changed_hook {
        prefix.push(format!("{property_name}Changed();"));
    }
    assert_cpp_setter_body_with_optional_notify(
        actual,
        &prefix,
        property_name,
        definition_name,
        header,
    );
}

/// A sidecar setter compares through the getter and writes the sidecar,
/// allocating it.
fn assert_cpp_sidecar_setter_body(
    actual: &[String],
    property_name: &str,
    group: &str,
    changed_hook: bool,
    definition_name: &str,
    header: &Path,
) {
    let mut prefix = vec![
        format!("if ({property_name}() == value)"),
        "{".to_owned(),
        "return;".to_owned(),
        "}".to_owned(),
        format!("m_{group}.ensureAllocated()->{property_name} = value;"),
    ];
    if changed_hook {
        prefix.push(format!("{property_name}Changed();"));
    }
    assert_cpp_setter_body_with_optional_notify(
        actual,
        &prefix,
        property_name,
        definition_name,
        header,
    );
}

fn assert_cpp_passthrough_setter_body(
    actual: &[String],
    property_name: &str,
    changed_hook: bool,
    definition_name: &str,
    header: &Path,
) {
    let mut prefix = vec![
        format!("if ({property_name}() == value)"),
        "{".to_owned(),
        "return;".to_owned(),
        "}".to_owned(),
        format!("set{}(value);", cpp_member_name(property_name)),
    ];
    if changed_hook {
        prefix.push(format!("{property_name}Changed();"));
    }
    assert_cpp_setter_body_with_optional_notify(
        actual,
        &prefix,
        property_name,
        definition_name,
        header,
    );
}

fn assert_cpp_setter_body_with_optional_notify(
    actual: &[String],
    prefix: &[String],
    property_name: &str,
    definition_name: &str,
    header: &Path,
) {
    let mut with_notify = prefix.to_vec();
    with_notify.push(format!(
        "notifyPropertyChanged({property_name}PropertyKey);"
    ));

    assert!(
        actual == prefix || actual == with_notify,
        "{}.{} generated setter body in {}",
        definition_name,
        property_name,
        header.display()
    );
}

#[derive(Debug)]
enum CppGetter {
    Body {
        signature: String,
        body: Vec<String>,
    },
    Declaration(String),
}

fn cpp_property_getter(header: &Path, property_name: &str) -> Option<CppGetter> {
    let source = read_cpp_runtime_source(header)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", header.display()));
    let getter = format!(" {property_name}()");
    let lines = source.lines().map(str::trim).collect::<Vec<_>>();

    for (index, line) in lines.iter().enumerate() {
        if !line.contains(&getter) {
            continue;
        }

        if line.ends_with(';') {
            return Some(CppGetter::Declaration((*line).to_owned()));
        }

        if let Some((signature, body_start)) = line.split_once('{') {
            let body_start = body_start.trim();
            if let Some(body) = body_start.strip_suffix('}') {
                return Some(CppGetter::Body {
                    signature: signature.trim().to_owned(),
                    body: cpp_trimmed_lines(body),
                });
            }

            let mut body = cpp_trimmed_lines(body_start);
            for next_line in &lines[index + 1..] {
                if *next_line == "}" {
                    return Some(CppGetter::Body {
                        signature: signature.trim().to_owned(),
                        body,
                    });
                }
                body.push((*next_line).to_owned());
            }

            panic!(
                "unterminated getter body for {property_name} in {}",
                header.display()
            );
        }

        assert_eq!(
            lines.get(index + 1).copied(),
            Some("{"),
            "missing getter body for {property_name} in {}",
            header.display()
        );
        let mut body = Vec::new();
        for next_line in &lines[index + 2..] {
            if *next_line == "}" {
                return Some(CppGetter::Body {
                    signature: (*line).to_owned(),
                    body,
                });
            }
            body.push((*next_line).to_owned());
        }

        panic!(
            "unterminated getter body for {property_name} in {}",
            header.display()
        );
    }

    None
}

fn assert_cpp_stored_field_getter_body(
    actual: &CppGetter,
    property_name: &str,
    expected_body: &[String],
    is_virtual: bool,
    is_override: bool,
    definition_name: &str,
    header: &Path,
) {
    let CppGetter::Body { signature, body } = actual else {
        panic!(
            "{}.{} generated getter is not a body in {}: {actual:?}",
            definition_name,
            property_name,
            header.display()
        );
    };
    assert!(
        signature.starts_with(if is_virtual { "virtual " } else { "inline " }),
        "{}.{} generated getter storage class in {}: {signature}",
        definition_name,
        property_name,
        header.display()
    );
    assert!(
        signature.contains(&format!(" {property_name}() const")),
        "{}.{} generated getter signature in {}: {signature}",
        definition_name,
        property_name,
        header.display()
    );
    assert_eq!(
        signature.contains(" override"),
        is_override,
        "{}.{} generated getter override marker in {}: {signature}",
        definition_name,
        property_name,
        header.display()
    );
    assert_eq!(
        body.as_slice(),
        expected_body,
        "{}.{} generated getter return member in {}",
        definition_name,
        property_name,
        header.display()
    );
}

fn assert_cpp_passthrough_getter_declaration(
    actual: &CppGetter,
    property_name: &str,
    definition_name: &str,
    header: &Path,
) {
    let CppGetter::Declaration(actual) = actual else {
        panic!(
            "{}.{} generated passthrough getter is not a declaration in {}: {actual:?}",
            definition_name,
            property_name,
            header.display()
        );
    };
    assert!(
        actual.starts_with("virtual "),
        "{}.{} generated passthrough getter storage class in {}: {actual}",
        definition_name,
        property_name,
        header.display()
    );
    assert!(
        actual.contains(&format!(" {property_name}() = 0;")),
        "{}.{} generated passthrough getter declaration in {}: {actual}",
        definition_name,
        property_name,
        header.display()
    );
    assert!(
        !actual.contains(" const "),
        "{}.{} generated passthrough getter unexpectedly const in {}: {actual}",
        definition_name,
        property_name,
        header.display()
    );
}

fn cpp_zero_declarations(header: &Path) -> BTreeSet<String> {
    let source = read_cpp_runtime_source(header)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", header.display()));
    cpp_zero_declarations_from_source(&source)
}

fn cpp_zero_declarations_from_source(source: &str) -> BTreeSet<String> {
    let mut declarations = BTreeSet::new();
    let mut current = Vec::<String>::new();

    for line in source.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }

        // A multiline function signature followed by a body is not a pure
        // virtual declaration. In particular, BitmapCache's first body line
        // ends in `!= 0;`, which otherwise looks like a trailing `= 0;`.
        if line.contains('{') {
            current.clear();
            continue;
        }

        if current.is_empty()
            && !((line.starts_with("virtual ") || line.starts_with("void "))
                && line.contains('(')
                && !line.contains('{'))
        {
            continue;
        }

        current.push(line.to_owned());
        if !line.ends_with(';') {
            continue;
        }

        let declaration = cpp_normalize_whitespace(&current.join(" "));
        current.clear();

        if declaration.ends_with("= 0;") {
            declarations.insert(declaration);
        }
    }

    declarations
}

#[test]
fn cpp_zero_declarations_do_not_consume_bitmask_setter_bodies() {
    let declarations = cpp_zero_declarations_from_source(
        "void cacheEnabled(bool value)\n\
         {\n\
             const bool prev = (m_CacheFlags & cacheEnabledBitmask) != 0;\n\
         }\n\
         virtual void actualHook(\n\
             bool value) = 0;\n\
         void overriddenHook(bool value) override = 0;",
    );
    assert!(cpp_zero_declaration(&declarations, "cacheEnabled").is_none());
    assert!(cpp_zero_declaration(&declarations, "actualHook").is_some());
    assert!(cpp_zero_declaration(&declarations, "overriddenHook").is_some());
    assert_eq!(declarations.len(), 2);
}

fn cpp_zero_declaration(declarations: &BTreeSet<String>, method_name: &str) -> Option<String> {
    let needle = format!("void {method_name}(");
    declarations
        .iter()
        .find(|declaration| declaration.contains(&needle))
        .cloned()
}

fn assert_cpp_value_setter_declaration(
    declaration: &str,
    property_name: &str,
    is_override: bool,
    definition_name: &str,
    header: &Path,
) {
    assert_cpp_void_zero_declaration_prefix(
        declaration,
        is_override,
        definition_name,
        property_name,
        header,
    );
    assert!(
        declaration.contains(&format!("void {property_name}(")),
        "{}.{} value setter declaration signature in {}: {declaration}",
        definition_name,
        property_name,
        header.display()
    );
}

fn assert_cpp_encoded_decode_declaration(
    declaration: &str,
    member: &str,
    is_override: bool,
    definition_name: &str,
    property_name: &str,
    header: &Path,
) {
    assert_cpp_void_zero_declaration_prefix(
        declaration,
        is_override,
        definition_name,
        property_name,
        header,
    );
    assert!(
        declaration.contains(&format!("void decode{member}(")) && declaration.contains(" value)"),
        "{}.{} encoded decode declaration signature in {}: {declaration}",
        definition_name,
        property_name,
        header.display()
    );
}

fn assert_cpp_encoded_copy_declaration(
    declaration: &str,
    member: &str,
    is_override: bool,
    definition_name: &str,
    property_name: &str,
    header: &Path,
) {
    assert_cpp_void_zero_declaration_prefix(
        declaration,
        is_override,
        definition_name,
        property_name,
        header,
    );
    assert!(
        declaration.contains(&format!("void copy{member}("))
            && declaration.contains(&format!("const {definition_name}Base& object)")),
        "{}.{} encoded copy declaration signature in {}: {declaration}",
        definition_name,
        property_name,
        header.display()
    );
}

fn assert_cpp_void_zero_declaration_prefix(
    declaration: &str,
    is_override: bool,
    definition_name: &str,
    property_name: &str,
    header: &Path,
) {
    assert!(
        declaration.starts_with(if is_override {
            "void "
        } else {
            "virtual void "
        }),
        "{}.{} pure-virtual declaration prefix in {}: {declaration}",
        definition_name,
        property_name,
        header.display()
    );
    assert!(
        declaration.ends_with("= 0;"),
        "{}.{} pure-virtual declaration terminator in {}: {declaration}",
        definition_name,
        property_name,
        header.display()
    );
    assert_eq!(
        declaration.contains(" override "),
        is_override,
        "{}.{} pure-virtual declaration override marker in {}: {declaration}",
        definition_name,
        property_name,
        header.display()
    );
}

fn cpp_normalize_whitespace(source: &str) -> String {
    source.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cpp_clone_constructed_type(clone_body: &str) -> Option<String> {
    clone_body.lines().find_map(|line| {
        let line = line.trim();
        let rest = line.strip_prefix("auto cloned = new ")?;
        Some(rest.strip_suffix("();").unwrap_or(rest).to_owned())
    })
}

fn cpp_copy_member_assignments(copy_body: &str) -> BTreeSet<String> {
    copy_body
        .split(';')
        .filter_map(|statement| {
            let statement = statement.trim();
            let rest = statement.strip_prefix("m_")?;
            let (member, copied_member) = rest
                .split_once(" = object.m_")
                .unwrap_or_else(|| panic!("bad generated member copy statement: {statement:?}"));
            let copied_member = copied_member.trim();
            assert_eq!(
                member, copied_member,
                "generated copy statement copies a different member: {statement:?}"
            );
            Some(member.to_owned())
        })
        .collect()
}

fn cpp_copy_encoded_property_hooks(copy_body: &str) -> BTreeSet<String> {
    copy_body
        .split(';')
        .filter_map(|statement| {
            let statement = statement.trim();
            if statement.contains("::") {
                return None;
            }
            let Some(rest) = statement.strip_prefix("copy") else {
                return None;
            };
            let Some(property_suffix) = rest.strip_suffix("(object)") else {
                return None;
            };
            Some(property_suffix.to_owned())
        })
        .collect()
}

fn cpp_copy_parent_calls(copy_body: &str) -> BTreeSet<String> {
    copy_body
        .split(';')
        .filter_map(|statement| {
            let statement = statement.trim();
            let (parent, method) = statement.split_once("::")?;
            (method == "copy(object)").then(|| parent.to_owned())
        })
        .collect()
}

fn cpp_notified_property_names(header: &Path) -> BTreeSet<String> {
    let source = read_cpp_runtime_source(header)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", header.display()));

    source
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let property = line.strip_prefix("notifyPropertyChanged(")?;
            let property = property.strip_suffix("PropertyKey);").unwrap_or_else(|| {
                panic!(
                    "bad generated notifyPropertyChanged call in {}: {line}",
                    header.display()
                )
            });
            Some(property.to_owned())
        })
        .collect()
}

fn cpp_changed_hook_names(header: &Path) -> BTreeSet<String> {
    let source = read_cpp_runtime_source(header)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", header.display()));

    source
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let property = line.strip_prefix("virtual void ")?;
            let property = property.strip_suffix("Changed() {}")?;
            Some(property.to_owned())
        })
        .collect()
}

fn cpp_trimmed_lines(source: &str) -> Vec<String> {
    source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_cpp_make_core_instance_type_keys(
    runtime_dir: &Path,
    constants: &BTreeMap<String, u16>,
) -> BTreeSet<u16> {
    let path = runtime_dir.join("include/rive/generated/core_registry.hpp");
    let source = read_cpp_runtime_source(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
    let mut keys = BTreeSet::new();
    let mut in_function = false;

    for line in source.lines() {
        let line = line.trim();

        if line.starts_with("static Core* makeCoreInstance") {
            in_function = true;
            continue;
        }
        if !in_function {
            continue;
        }
        if line.starts_with("static void setId") {
            break;
        }

        let Some(rest) = line.strip_prefix("case ") else {
            continue;
        };
        let case = rest.trim_end_matches(':').trim();
        let key = constants
            .get(case)
            .copied()
            .unwrap_or_else(|| panic!("missing generated constant {case} in {}", path.display()));
        keys.insert(key);
    }

    keys
}

fn parse_cpp_parent_type_keys(runtime_dir: &Path) -> Vec<u16> {
    let path = runtime_dir.join("src/generated/core_type_tree.cpp");
    let source = read_cpp_runtime_source(&path).expect("generated core type tree");
    let table = source
        .split_once("static const uint16_t parentTypeKeys[")
        .expect("parent table declaration")
        .1;
    let (count, table) = table.split_once("] = {").expect("parent table initializer");
    let count: usize = count.parse().expect("parent table size");
    let (table, implementation) = table.split_once("};").expect("parent table end");
    let parents: Vec<u16> = table
        .split(',')
        .map(|key| key.trim().parse().expect("parent type key"))
        .collect();
    assert_eq!(parents.len(), count, "complete parent table");
    assert_eq!(parents.first(), Some(&0), "zero terminates ancestry");
    assert_eq!(
        cpp_normalize_whitespace(implementation),
        cpp_normalize_whitespace(&format!(
            "bool Core::hasAncestor(uint16_t type, uint16_t typeKey) {{ while (type < {count} && (type = parentTypeKeys[type]) != 0) {{ if (type == typeKey) {{ return true; }} }} return false; }}"
        ))
    );
    let core =
        std::fs::read_to_string(runtime_dir.join("include/rive/core.hpp")).expect("Core header");
    assert!(
        cpp_normalize_whitespace(&core).contains(
            "uint16_t type = coreType(); return type == typeKey || hasAncestor(type, typeKey);"
        ),
        "Core tests exact type before walking ancestors"
    );
    parents
}

fn parse_cpp_deserialize_property_keys(
    header: &Path,
    constants: &BTreeMap<String, u16>,
) -> BTreeSet<u16> {
    let source = read_cpp_runtime_source(header)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", header.display()));
    let mut keys = BTreeSet::new();
    let mut in_deserialize = false;

    for line in source.lines() {
        let line = line.trim();

        if line.starts_with("bool deserialize(uint16_t propertyKey") {
            in_deserialize = true;
            continue;
        }
        if !in_deserialize {
            continue;
        }
        if line.starts_with("protected:") || line.starts_with("};") {
            break;
        }

        let Some(rest) = line.strip_prefix("case ") else {
            continue;
        };
        let case = rest.trim_end_matches(':').trim();
        let key = constants
            .get(case)
            .copied()
            .unwrap_or_else(|| panic!("missing generated constant {case} in {}", header.display()));
        keys.insert(key);
    }

    keys
}

fn parse_generated_class_constants(runtime_dir: &Path) -> BTreeMap<String, u16> {
    let mut constants = BTreeMap::new();
    collect_generated_class_constants(&runtime_dir.join("include/rive/generated"), &mut constants);
    constants
}

fn collect_generated_class_constants(dir: &Path, constants: &mut BTreeMap<String, u16>) {
    for entry in std::fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", dir.display()))
    {
        let entry = entry.unwrap_or_else(|err| panic!("failed to read dir entry: {err}"));
        let path = entry.path();
        if path.is_dir() {
            collect_generated_class_constants(&path, constants);
            continue;
        }

        if path.extension().and_then(|ext| ext.to_str()) != Some("hpp") {
            continue;
        }

        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if !stem.ends_with("_base") {
            continue;
        }

        let source = read_cpp_runtime_source(&path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
        let class_name = source
            .lines()
            .find_map(|line| {
                let line = line.trim();
                let rest = line.strip_prefix("class ")?;
                let name = rest.split_whitespace().next()?;
                // Runtime mixin headers forward-declare Core before their
                // own non-Core class definition.
                (!name.ends_with(';')).then_some(name)
            })
            .unwrap_or_else(|| panic!("missing class declaration in {}", path.display()));

        for (name, value) in parse_u16_constants_from_source(&source, &path) {
            constants.insert(format!("{class_name}::{name}"), value);
        }
    }
}

fn parse_cpp_runtime_mixin_consumers(
    runtime_dir: &Path,
    mixin: &RuntimeMixin,
    constants: &BTreeMap<String, u16>,
) -> BTreeSet<u16> {
    let path = cpp_generated_source_for(runtime_dir, mixin.file);
    let source = read_cpp_runtime_source(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
    let signature = format!("{0}Base* {0}Base::from(Core* object)", mixin.name);
    let (_, body) = source.split_once(&signature).unwrap_or_else(|| {
        panic!(
            "missing runtime mixin projection {signature} in {}",
            path.display()
        )
    });
    let mut consumers = BTreeSet::new();
    let mut pending_owner = None::<String>;
    let mut has_switch = false;
    let mut has_null_fallback = false;
    for line in body.lines().map(str::trim).filter(|line| !line.is_empty()) {
        match line {
            "{" | "}" => {}
            "switch (object->coreType())" => {
                assert!(
                    !has_switch,
                    "duplicate mixin consumer switch in {}",
                    path.display()
                );
                has_switch = true;
            }
            "return nullptr;" => {
                assert!(
                    pending_owner.is_none(),
                    "mixin case missing cast in {}",
                    path.display()
                );
                has_null_fallback = true;
            }
            _ => {
                if let Some(case) = line.strip_prefix("case ") {
                    assert!(has_switch && !has_null_fallback);
                    assert!(
                        pending_owner.is_none(),
                        "mixin case missing cast in {}",
                        path.display()
                    );
                    let case = case.strip_suffix(':').expect("mixin case terminator");
                    let owner = case.strip_suffix("::typeKey").expect("mixin Core type key");
                    let key = *constants.get(case).unwrap_or_else(|| {
                        panic!("missing generated constant {case} in {}", path.display())
                    });
                    assert!(consumers.insert(key), "duplicate mixin consumer {case}");
                    pending_owner = Some(owner.to_owned());
                } else if let Some(cast) = line.strip_prefix("return object->as<") {
                    let owner = cast.strip_suffix(">();").expect("mixin cast terminator");
                    assert_eq!(
                        pending_owner.take().as_deref(),
                        Some(owner),
                        "mixin cast owner in {}",
                        path.display()
                    );
                } else {
                    panic!(
                        "unrecognized mixin projection line in {}: {line}",
                        path.display()
                    );
                }
            }
        }
    }
    assert!(has_switch && has_null_fallback && pending_owner.is_none());
    consumers
}

fn parse_cpp_core_registry_property_field_ids(
    runtime_dir: &Path,
    constants: &BTreeMap<String, u16>,
) -> BTreeMap<u16, CoreRegistryFieldKind> {
    let path = runtime_dir.join("include/rive/generated/core_registry.hpp");
    let source = read_cpp_runtime_source(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));

    let mut in_function = false;
    let mut pending_cases = Vec::<String>::new();
    let mut pending_class = None::<String>;
    let mut field_ids = BTreeMap::new();

    for line in source.lines() {
        let line = line.trim();

        if line.starts_with("static int propertyFieldId") {
            in_function = true;
            continue;
        }
        if !in_function {
            continue;
        }
        if line.starts_with("static bool isCallback") {
            break;
        }

        if let Some(rest) = line.strip_prefix("case ") {
            let rest = rest.trim();
            if let Some(class) = rest.strip_suffix("::") {
                pending_class = Some(class.to_string());
            } else {
                let case = rest.trim_end_matches(':').trim();
                pending_cases.push(case.to_string());
            }
            continue;
        }

        if let Some(class) = pending_class.take() {
            if line.ends_with("PropertyKey:") {
                pending_cases.push(format!("{}::{}", class, line.trim_end_matches(':')));
                continue;
            }
        }

        let kind = if line.contains("return CoreUintType::id")
            || line.contains("return CoreIdType::id")
            || line.contains("return CoreUint64Type::id")
        {
            Some(CoreRegistryFieldKind::Uint)
        } else if line.contains("return CoreIntType::id") {
            Some(CoreRegistryFieldKind::Int)
        } else if line.contains("return CoreStringType::id")
            || line.contains("return CoreBytesType::id")
        {
            Some(CoreRegistryFieldKind::StringOrBytes)
        } else if line.contains("return CoreDoubleType::id") {
            Some(CoreRegistryFieldKind::Double)
        } else if line.contains("return CoreColorType::id") {
            Some(CoreRegistryFieldKind::Color)
        } else if line.contains("return CoreBoolType::id") {
            Some(CoreRegistryFieldKind::Bool)
        } else {
            None
        };

        if let Some(kind) = kind {
            for case in pending_cases.drain(..) {
                let key = constants
                    .get(&case)
                    .copied()
                    .unwrap_or_else(|| panic!("missing generated constant {case}"));
                let previous = field_ids.insert(key, kind);
                assert!(
                    previous.is_none() || previous == Some(kind),
                    "conflicting CoreRegistry field ids for property key {key}"
                );
            }
        }
    }

    field_ids
}

fn parse_cpp_core_registry_setter_field_kinds(
    runtime_dir: &Path,
    constants: &BTreeMap<String, u16>,
) -> BTreeMap<u16, FieldKind> {
    let path = runtime_dir.join("include/rive/generated/core_registry.hpp");
    let source = read_cpp_runtime_source(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));

    let mut current_kind = None::<FieldKind>;
    let mut pending_class = None::<String>;
    let mut setters = BTreeMap::new();

    for line in source.lines() {
        let line = line.trim();

        current_kind = match line {
            line if line.starts_with("static void setId") => Some(FieldKind::Uint),
            line if line.starts_with("static void setUint") => Some(FieldKind::Uint),
            line if line.starts_with("static void setInt") => Some(FieldKind::Int),
            line if line.starts_with("static void setString") => Some(FieldKind::String),
            line if line.starts_with("static void setColor") => Some(FieldKind::Color),
            line if line.starts_with("static void setBool") => Some(FieldKind::Bool),
            line if line.starts_with("static void setDouble") => Some(FieldKind::Double),
            line if line.starts_with("static void setCallback") => Some(FieldKind::Callback),
            line if line.starts_with("static Id getId") => break,
            _ => current_kind,
        };

        let Some(kind) = current_kind else {
            continue;
        };

        if let Some(rest) = line.strip_prefix("case ") {
            let rest = rest.trim();
            if let Some(class) = rest.strip_suffix("::") {
                pending_class = Some(class.to_string());
            } else {
                let case = rest.trim_end_matches(':').trim();
                let key = constants
                    .get(case)
                    .copied()
                    .unwrap_or_else(|| panic!("missing generated constant {case}"));
                let previous = setters.insert(key, kind);
                assert!(
                    previous.is_none() || previous == Some(kind),
                    "conflicting CoreRegistry setter kinds for property key {key}"
                );
            }
            continue;
        }

        if let Some(class) = pending_class.take() {
            if line.ends_with("PropertyKey:") {
                let case = format!("{}::{}", class, line.trim_end_matches(':'));
                let key = constants
                    .get(&case)
                    .copied()
                    .unwrap_or_else(|| panic!("missing generated constant {case}"));
                let previous = setters.insert(key, kind);
                assert!(
                    previous.is_none() || previous == Some(kind),
                    "conflicting CoreRegistry setter kinds for property key {key}"
                );
                continue;
            }
        }
    }

    setters
}

fn parse_cpp_core_registry_getter_field_kinds(
    runtime_dir: &Path,
    constants: &BTreeMap<String, u16>,
) -> BTreeMap<u16, FieldKind> {
    let path = runtime_dir.join("include/rive/generated/core_registry.hpp");
    let source = read_cpp_runtime_source(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));

    let mut current_kind = None::<FieldKind>;
    let mut pending_class = None::<String>;
    let mut getters = BTreeMap::new();

    for line in source.lines() {
        let line = line.trim();

        current_kind = match line {
            line if line.starts_with("static Id getId") => Some(FieldKind::Uint),
            line if line.starts_with("static uint32_t getUint") => Some(FieldKind::Uint),
            line if line.starts_with("static uint64_t getUint64") => Some(FieldKind::Uint),
            line if line.starts_with("static int32_t getInt") => Some(FieldKind::Int),
            line if line.starts_with("static std::string getString") => Some(FieldKind::String),
            line if line.starts_with("static int getColor") => Some(FieldKind::Color),
            line if line.starts_with("static bool getBool") => Some(FieldKind::Bool),
            line if line.starts_with("static float getDouble") => Some(FieldKind::Double),
            line if line.starts_with("static int propertyFieldId") => break,
            _ => current_kind,
        };

        let Some(kind) = current_kind else {
            continue;
        };

        if let Some(rest) = line.strip_prefix("case ") {
            let rest = rest.trim();
            if let Some(class) = rest.strip_suffix("::") {
                pending_class = Some(class.to_string());
            } else {
                let case = rest.trim_end_matches(':').trim();
                let key = constants
                    .get(case)
                    .copied()
                    .unwrap_or_else(|| panic!("missing generated constant {case}"));
                let previous = getters.insert(key, kind);
                assert!(
                    previous.is_none() || previous == Some(kind),
                    "conflicting CoreRegistry getter kinds for property key {key}"
                );
            }
            continue;
        }

        if let Some(class) = pending_class.take() {
            if line.ends_with("PropertyKey:") {
                let case = format!("{}::{}", class, line.trim_end_matches(':'));
                let key = constants
                    .get(&case)
                    .copied()
                    .unwrap_or_else(|| panic!("missing generated constant {case}"));
                let previous = getters.insert(key, kind);
                assert!(
                    previous.is_none() || previous == Some(kind),
                    "conflicting CoreRegistry getter kinds for property key {key}"
                );
                continue;
            }
        }
    }

    getters
}

fn parse_cpp_core_registry_callback_property_keys(
    runtime_dir: &Path,
    constants: &BTreeMap<String, u16>,
) -> BTreeSet<u16> {
    let path = runtime_dir.join("include/rive/generated/core_registry.hpp");
    let source = read_cpp_runtime_source(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));

    let mut in_function = false;
    let mut pending_class = None::<String>;
    let mut callback_keys = BTreeSet::new();

    for line in source.lines() {
        let line = line.trim();

        if line.starts_with("static bool isCallback") {
            in_function = true;
            continue;
        }
        if !in_function {
            continue;
        }
        if line.starts_with("static uint16_t propertyOwnerTypeKey") {
            break;
        }

        if let Some(rest) = line.strip_prefix("case ") {
            let rest = rest.trim();
            if let Some(class) = rest.strip_suffix("::") {
                pending_class = Some(class.to_string());
            } else {
                let case = rest.trim_end_matches(':').trim();
                let key = constants
                    .get(case)
                    .copied()
                    .unwrap_or_else(|| panic!("missing generated constant {case}"));
                callback_keys.insert(key);
            }
            continue;
        }

        if let Some(class) = pending_class.take() {
            if line.ends_with("PropertyKey:") {
                let case = format!("{}::{}", class, line.trim_end_matches(':'));
                let key = constants
                    .get(&case)
                    .copied()
                    .unwrap_or_else(|| panic!("missing generated constant {case}"));
                callback_keys.insert(key);
                continue;
            }
        }
    }

    callback_keys
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CppPropertyOwner {
    Core(String),
    Mixin(String),
}

fn parse_cpp_core_registry_object_supports_property(
    runtime_dir: &Path,
    constants: &BTreeMap<String, u16>,
) -> BTreeMap<u16, CppPropertyOwner> {
    let path = runtime_dir.join("include/rive/generated/core_registry.hpp");
    let source = read_cpp_runtime_source(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));

    let mut in_function = false;
    let mut pending_cases = Vec::<String>::new();
    let mut pending_class = None::<String>;
    let mut supports = BTreeMap::new();
    let mut in_mixin_function = false;
    let mut saw_zero_default = false;
    let mut saw_owner_lookup = false;
    let mut saw_dispatch = false;

    for line in source.lines() {
        let line = line.trim();

        if line.starts_with("static uint16_t propertyOwnerTypeKey") {
            in_function = true;
            continue;
        }
        if !in_function {
            continue;
        }
        if line.starts_with("static bool objectSupportsProperty") {
            assert!(
                saw_zero_default,
                "normal-owner function terminates with zero"
            );
            in_mixin_function = true;
            continue;
        }
        if line == "return 0;" {
            assert!(!in_mixin_function && pending_cases.is_empty() && pending_class.is_none());
            saw_zero_default = true;
            continue;
        }
        if line == "uint16_t owner = propertyOwnerTypeKey(propertyKey);" {
            assert!(in_mixin_function);
            saw_owner_lookup = true;
            continue;
        }
        if line == "return owner != 0 && object->isTypeOf(owner);" {
            assert!(saw_owner_lookup);
            saw_dispatch = true;
            break;
        }

        if let Some(rest) = line.strip_prefix("case ") {
            let rest = rest.trim();
            if let Some(class) = rest.strip_suffix("::") {
                pending_class = Some(class.to_string());
            } else {
                let case = rest.trim_end_matches(':').trim();
                pending_cases.push(case.to_string());
            }
            continue;
        }

        if let Some(class) = pending_class.take() {
            if line.ends_with("PropertyKey:") {
                pending_cases.push(format!("{}::{}", class, line.trim_end_matches(':')));
                continue;
            }
        }

        let owner = if let Some(owner) = line
            .strip_prefix("return ")
            .and_then(|rest| rest.strip_suffix("::typeKey;"))
        {
            assert!(!in_mixin_function, "normal owner in propertyOwnerTypeKey");
            assert!(
                constants.contains_key(&format!("{owner}::typeKey")),
                "known owner {owner}"
            );
            CppPropertyOwner::Core(owner.to_owned())
        } else if let Some(owner) = line
            .strip_prefix("return ")
            .and_then(|rest| rest.strip_suffix("::from(object) != nullptr;"))
        {
            assert!(in_mixin_function, "mixin owner in objectSupportsProperty");
            CppPropertyOwner::Mixin(owner.to_owned())
        } else {
            assert!(
                !line.starts_with("return "),
                "unrecognized objectSupportsProperty return line: {line}",
            );
            continue;
        };

        for case in pending_cases.drain(..) {
            let key = constants
                .get(&case)
                .copied()
                .unwrap_or_else(|| panic!("missing generated constant {case}"));
            let previous = supports.insert(key, owner.clone());
            assert!(
                previous.is_none() || previous.as_ref() == Some(&owner),
                "conflicting objectSupportsProperty owners for property key {key}"
            );
        }
    }

    assert!(
        pending_cases.is_empty(),
        "unresolved objectSupportsProperty cases: {pending_cases:?}"
    );
    assert!(
        pending_class.is_none(),
        "unresolved objectSupportsProperty class"
    );
    assert!(saw_dispatch, "complete property-owner/mixin dispatch");
    assert!(!supports.is_empty(), "property support entries");
    supports
}

fn parse_u16_constants(header: &Path) -> BTreeMap<String, u16> {
    let source = read_cpp_runtime_source(header)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", header.display()));
    parse_u16_constants_from_source(&source, header)
}

fn parse_u32_constants(header: &Path) -> BTreeMap<String, u32> {
    let source = read_cpp_runtime_source(header)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", header.display()));
    let mut constants = BTreeMap::new();

    for line in source.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("static const uint32_t ") else {
            continue;
        };
        let Some((name, value)) = rest.split_once(" = ") else {
            continue;
        };
        let Some(value) = value.strip_suffix(';') else {
            continue;
        };
        constants.insert(
            name.to_string(),
            parse_u32_constant_value(value, &format!("{}::{name}", header.display())),
        );
    }

    constants
}

fn parse_cpp_member_initializers(header: &Path) -> BTreeMap<String, String> {
    let source = read_cpp_runtime_source(header)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", header.display()));
    let mut initializers = BTreeMap::new();

    for line in source.lines() {
        let line = line.trim();
        if !line.ends_with(';') {
            continue;
        }

        let Some((type_name, rest)) = line.split_once(" m_") else {
            continue;
        };
        if !matches!(
            type_name,
            "bool"
                | "float"
                | "int"
                | "int16_t"
                | "int32_t"
                | "std::string"
                | "uint8_t"
                | "uint16_t"
                | "uint32_t"
                | "Id"
                | "uint64_t"
        ) {
            continue;
        }

        let Some((member, value)) = rest.split_once(" = ") else {
            continue;
        };
        let Some(value) = value.strip_suffix(';') else {
            continue;
        };

        initializers.insert(member.to_string(), value.to_string());
    }

    initializers
}

fn cpp_member_name(property_name: &str) -> String {
    let mut chars = property_name.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };

    let mut member = String::new();
    member.push(first.to_ascii_uppercase());
    member.extend(chars);
    member
}

fn cpp_has_stored_bool_bitmask(property: &Property) -> bool {
    property.runtime_type == FieldKind::Bool
        && property
            .bitmask_passthrough
            .is_some_and(|mask| !mask.host_provided)
}

/// A field of several bits inside a stored bitmask (`passthroughBitWidth`):
/// Text's verticalTrimTopValue is the low byte of verticalTrimValue.
fn cpp_has_stored_field_bitmask(property: &Property) -> bool {
    property.runtime_type != FieldKind::Bool
        && property
            .bitmask_passthrough
            .is_some_and(|mask| !mask.host_provided)
}

/// The C++ value type of an unsigned bitmask field.
fn cpp_bitmask_field_type(property: &Property) -> &'static str {
    match property.uint_storage() {
        Some(UintStorage::Uint8) => "uint8_t",
        Some(UintStorage::Uint16) => "uint16_t",
        Some(UintStorage::Uint32) => "uint32_t",
        other => panic!(
            "{} is a bitmask field of unsupported storage {other:?}",
            property.name
        ),
    }
}

fn parse_cpp_stored_field_initializer(
    kind: FieldKind,
    cpp_value: &str,
    label: &str,
) -> StoredFieldInitializer {
    match kind {
        FieldKind::Bool => StoredFieldInitializer::Bool(parse_bool_initializer(cpp_value, label)),
        FieldKind::Color => {
            StoredFieldInitializer::Color(parse_color_initializer(cpp_value, label))
        }
        FieldKind::Double => {
            StoredFieldInitializer::Double(parse_float_initializer(cpp_value, label))
        }
        FieldKind::String => {
            StoredFieldInitializer::String(parse_string_initializer(cpp_value, label))
        }
        FieldKind::Int => StoredFieldInitializer::Int(parse_int_initializer(cpp_value, label)),
        FieldKind::Uint => StoredFieldInitializer::Uint(parse_uint_initializer(cpp_value, label)),
        FieldKind::Bytes | FieldKind::Callback => {
            panic!("{label} unexpectedly has a stored-field initializer for {kind:?}");
        }
    }
}

fn parse_bool_initializer(value: &str, label: &str) -> bool {
    match value {
        "true" => true,
        "false" => false,
        _ => panic!("{label} has bad bool initializer {value:?}"),
    }
}

fn parse_color_initializer(value: &str, label: &str) -> u32 {
    if let Some(hex) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16)
            .unwrap_or_else(|err| panic!("{label} has bad color initializer {value:?}: {err}"))
    } else {
        value
            .parse::<u32>()
            .unwrap_or_else(|err| panic!("{label} has bad color initializer {value:?}: {err}"))
    }
}

fn parse_float_initializer(value: &str, label: &str) -> f32 {
    value
        .strip_suffix('f')
        .unwrap_or(value)
        .parse::<f32>()
        .unwrap_or_else(|err| panic!("{label} has bad float initializer {value:?}: {err}"))
}

fn parse_string_initializer(value: &str, label: &str) -> &'static str {
    match value {
        "\"\"" => "",
        "\"https://public.rive.app/cdn/uuid\"" => "https://public.rive.app/cdn/uuid",
        // DataConverterStringTemplate's delimiters (upstream c63a5ba0); the
        // generator escapes the dollar sign.
        "\"\\x24{\"" => "${",
        "\"}\"" => "}",
        _ => panic!("{label} has unsupported string initializer {value:?}"),
    }
}

fn parse_int_initializer(value: &str, label: &str) -> i32 {
    value
        .parse::<i32>()
        .unwrap_or_else(|err| panic!("{label} has bad int initializer {value:?}: {err}"))
}

fn parse_uint_initializer(value: &str, label: &str) -> u64 {
    match value {
        "-1" | "kEmptyId" => u64::from(u32::MAX),
        "Core::invalidPropertyKey" => 0,
        _ => value
            .parse::<u64>()
            .unwrap_or_else(|err| panic!("{label} has bad uint initializer {value:?}: {err}")),
    }
}

fn parse_u32_constant_value(value: &str, label: &str) -> u32 {
    if let Some((lhs, rhs)) = value.split_once(" << ") {
        let base = lhs
            .strip_suffix('u')
            .unwrap_or(lhs)
            .parse::<u32>()
            .unwrap_or_else(|err| panic!("{label} has bad u32 shift base {value:?}: {err}"));
        let shift = rhs
            .parse::<u32>()
            .unwrap_or_else(|err| panic!("{label} has bad u32 shift amount {value:?}: {err}"));
        return base
            .checked_shl(shift)
            .unwrap_or_else(|| panic!("{label} has overflowing u32 shift {value:?}"));
    }

    value
        .strip_suffix('u')
        .unwrap_or(value)
        .parse::<u32>()
        .unwrap_or_else(|err| panic!("{label} has bad u32 constant {value:?}: {err}"))
}

fn parse_u16_constants_from_source(source: &str, header: &Path) -> BTreeMap<String, u16> {
    let mut constants = BTreeMap::new();

    for line in source.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("static const uint16_t ") else {
            continue;
        };
        let Some((name, value)) = rest.split_once(" = ") else {
            continue;
        };
        let Some(value) = value.strip_suffix(';') else {
            continue;
        };
        let value = value.parse::<u16>().unwrap_or_else(|err| {
            panic!("bad u16 constant in {}: {line}: {err}", header.display())
        });
        constants.insert(name.to_string(), value);
    }

    constants
}
