use nux_schema::{
    CoreRegistryFieldKind, FieldKind, StoredFieldInitializer, UintStorage,
    core_registry_field_kind_by_property_key, core_registry_getter_field_kind_by_property_key,
    core_registry_setter_field_kind_by_property_key, definition_by_name, definition_by_type_key,
    generated::{DEFINITIONS, ObjectKind, RUNTIME_MIXINS},
    is_callback_property_key, object_supports_property, runtime_mixin_by_name,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[test]
fn generated_schema_exposes_current_runtime_definition_set() {
    // Reconciled upstream through cdeabe75; forward overlays remain. Since
    // then: AngularGradient, DataConverterStringTemplate, StringTemplateArgument
    // with its Number and String kinds, and TextStyleDecoration. CSS layout
    // adds LayoutCssStyle, BoxBorder, BoxGradient, BoxShadow, BoxPaint, and
    // BoxFilter (61000 to 61006, including TextStyleCssText, docs/CSS_LAYOUT.md).
    // Live-move records add LiveStep, LiveStepUnit and LiveFlight
    // (62001–62003). Keyed lists add KeyedRowArtboard (60003), and spring
    // easings SpringInterpolator (60004), transitions PropertyTransition
    // (60005), AnimationFollow (60006), DragSource (60007), ScriptInputImage
    // (60008), ScriptInputVideo (60009), and KeyFrameHaptic (60010). Declarative GPU shaders and native
    // 3D models add ShaderDrawable..Model3d (63000–63014), and procedural Luau
    // 3D scenes add Scene3d (63100), Scene3dEventSlot (63101),
    // ScriptInputModel3d (63102), and ScriptInputMaterial3d (63103).
    assert_eq!(DEFINITIONS.len(), 403);
    assert!(definition_by_name("Folder").is_none());
    assert!(definition_by_type_key(102).is_none());
    assert_eq!(
        definition_by_name("ViewModelPropertyAssetBlob")
            .expect("blob property definition")
            .type_key
            .int,
        1043
    );
    assert_eq!(
        definition_by_name("ViewModelInstanceAssetBlob")
            .expect("blob instance definition")
            .type_key
            .int,
        1044
    );

    let runtime_property_count = DEFINITIONS
        .iter()
        .flat_map(|definition| definition.properties)
        .count();
    // cdeabe75 restores Stroke.position (470), an animatable uint8 property.
    // Since then: StringTemplateArgument's name and its String and Number
    // kinds' propertyValue (481 to 483) and DataConverterStringTemplate's
    // delimiters (485, 486), from upstream c63a5ba0; PaintImage's artboardId
    // (487) from upstream's artboard paint sources; LinearGradient's
    // transform (1103 to 1107) from upstream's angular gradients; Video's
    // paused, position, duration, ended, state and drawnByScript (60016 to
    // 60021); and TextStyleDecoration's line (60022). CSS layout and text add 114
    // (61000 to 61113): LayoutCssStyle's 93, BoxGradient's 12, BoxPaint's 4,
    // BoxBorder's 2, BoxShadow's 1 and TextStyleCssText's 2.
    // LiveStep adds 4, LiveStepUnit 6 and LiveFlight 17 (62006 to 62012, 62026
    // and 62029 to 62047).
    // Upstream 8ea42e0e adds TextInput.maxCharacters/maxLines (489, 490).
    // Global text styles add TextStyleReference/TextStyleGlobal and artboardId (493).
    // Upstream 542aa31c adds StateMachineListener.phaseValue (535).
    // Upstream 515eb61d adds LayoutComponentStyle.aspectRatioAxisValue (546),
    // stored but not read by CSS-mode layout.
    // StateTransition's isHold (60023) and ArtboardComponentList's
    // rowArtboardId (60024) and isPageRows (60026) are Nuxie augmentations,
    // and KeyedRowArtboard adds its artboardId (60025). SpringInterpolator
    // adds its bounce, stiffness, damping and mass (60029 to 60032),
    // PropertyTransition its five (60033 to 60037), AnimationFollow its six
    // (60038 to 60043), DragSource its four (60044 to 60047), and
    // ScriptInputImage and ScriptInputVideo their two (60048, 60049).
    // TextValueRun's pressable (60050) is a Nuxie augmentation.
    // PropertyTransition's endEvent (60051) and StateMachineLayer's
    // blendMode, mixValue, and mixInputId (60052 to 60054) add four more.
    // Declarative GPU shaders and Model3d (63000–63073) add 59, Scene3d,
    // Scene3dEventSlot, ScriptInputModel3d, and ScriptInputMaterial3d
    // (63100–63112) add 12, BoxFilter (61120–61135) + LiveFlight
    // filterBlur/backdropBlur (62048–62049) add 18 more, and KeyFrameHaptic
    // (60055–60056) + LayoutCssStyle.hapticPrepare (61114) add 3 more.
    assert_eq!(runtime_property_count, 960);

    let animatable_property_count = DEFINITIONS
        .iter()
        .flat_map(|definition| definition.properties)
        .filter(|property| property.animates)
        .count();
    // Video's loop, muted, volume, playbackRate, loopStart, loopEnd, paused
    // and position animate since its native property migration. Of CSS
    // layout's, 71 animate: LayoutCssStyle's 57 (its numbers and its
    // visibility, which holds), BoxGradient's 9, BoxPaint's 4 and BoxShadow's
    // spread.
    // LiveFlight's progress, pathX, pathY, fade, four corners, seven shadow
    // controls, and filterBlur/backdropBlur add 17; text limits do not animate.
    // Declarative GPU shaders and Model3d add 33, Scene3d's paused, timeScale,
    // and exposure add 3, and BoxFilter's 16 properties animate.
    assert_eq!(animatable_property_count, 382);

    #[cfg(feature = "schema-metadata")]
    {
        let grouped_property_count = DEFINITIONS
            .iter()
            .flat_map(|definition| definition.properties)
            .filter(|property| property.group.is_some())
            .count();
        // Live-move records and text limits add no groups or non-coop fields, and
        // among them LiveStep's flightAnimationId (62030) and LiveStepUnit's
        // transfers (62029) are described.
        assert_eq!(grouped_property_count, 73);
    }

    let non_coop_property_count = DEFINITIONS
        .iter()
        .flat_map(|definition| definition.properties)
        .filter(|property| !property.coop)
        .count();
    assert_eq!(non_coop_property_count, 8);

    #[cfg(feature = "schema-metadata")]
    {
        let described_property_count = DEFINITIONS
            .iter()
            .flat_map(|definition| definition.properties)
            .filter(|property| property.description.is_some())
            .count();
        // Video's paused, position, duration, ended, state and drawnByScript and
        // TextStyleDecoration's line are described, and so is each of CSS
        // layout's 112 and CSS text's 2.
        // StateTransition's isHold (60023) and ArtboardComponentList's
        // rowArtboardId (60024), Nuxie augmentations, are described, and so are LiveStep's flightAnimationId (62030) and LiveStepUnit's
        // transfers (62029), LiveFlight's key and sizeMode (62031, 62032), and
        // upstream 515eb61d's aspectRatioAxisValue (546), KeyedRowArtboard's
        // artboardId (60025) and ArtboardComponentList's isPageRows (60026), and
        // SpringInterpolator's bounce, stiffness, damping and mass (60029 to 60032),
        // PropertyTransition's five (60033 to 60037), AnimationFollow's six
        // (60038 to 60043), DragSource's four (60044 to 60047), and
        // ScriptInputImage and ScriptInputVideo's two (60048, 60049), and
        // TextValueRun's pressable (60050), PropertyTransition's endEvent (60051),
        // and StateMachineLayer's blendMode, mixValue, and mixInputId (60052 to 60054).
        // Declarative GPU shaders and Model3d add 40 described properties, Scene3d,
        // Scene3dEventSlot, ScriptInputModel3d, and ScriptInputMaterial3d add 12,
        // and BoxFilter (16) + LiveFlight filterBlur/backdropBlur (2) add 18 more,
        // and KeyFrameHaptic (2) + LayoutCssStyle.hapticPrepare (1) add 3 more.
        assert_eq!(described_property_count, 697);
    }
}

#[test]
fn stroke_position_definition_matches_upstream_cdeabe75() {
    let definition = definition_by_type_key(24).expect("stroke");
    let property = definition.property_by_key(470).expect("stroke position");
    assert_eq!(property.name, "position");
    assert_eq!(property.runtime_type, FieldKind::Uint);
    assert_eq!(property.uint_storage(), Some(UintStorage::Uint8));
    assert_eq!(
        property.stored_field_initializer(),
        Some(StoredFieldInitializer::Uint(1))
    );
    assert!(property.animates);
    assert!(property.bindable);
    assert!(object_supports_property(24, 470));
    assert_eq!(
        core_registry_field_kind_by_property_key(470),
        Some(CoreRegistryFieldKind::Uint)
    );
}

#[test]
fn pointer_button_definition_matches_upstream_2dbbfe18() {
    let definition = definition_by_type_key(155).expect("pointer button input");
    assert_eq!(definition.name, "ListenerInputTypePointerButton");
    let property = definition
        .property_by_key(468)
        .expect("pointer button value");
    assert_eq!(property.name, "pointerButtonValue");
    assert_eq!(property.runtime_type, FieldKind::Uint);
    assert_eq!(property.uint_storage(), Some(UintStorage::Uint8));
    assert_eq!(
        property.stored_field_initializer(),
        Some(StoredFieldInitializer::Uint(0))
    );
    assert!(object_supports_property(155, 468));
    assert!(object_supports_property(155, 965));
    assert!(!object_supports_property(658, 468));
    assert_eq!(
        core_registry_field_kind_by_property_key(468),
        Some(CoreRegistryFieldKind::Uint)
    );
}

#[test]
fn generated_schema_metadata_matches_reconciled_pinned_seed_json() {
    let defs = schema_defs_json();
    let expected_files = defs
        .iter()
        .filter_map(|(file, json)| {
            (json_bool_or_default(json, "runtime", true)
                && json_key_fits_u16(json)
                && !json_bool_or_default(json, "isMixin", false))
            .then_some(file.clone())
        })
        .collect::<BTreeSet<_>>();
    let actual_files = DEFINITIONS
        .iter()
        .filter(|definition| is_upstream_definition(definition))
        .map(|definition| definition.file.to_owned())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        actual_files, expected_files,
        "generated definition set should exactly match reconciled pinned seed and forward-overlay files"
    );

    for definition in DEFINITIONS
        .iter()
        .filter(|definition| is_upstream_definition(definition))
    {
        let json = defs
            .get(definition.file)
            .unwrap_or_else(|| panic!("missing JSON definition for {}", definition.file));

        assert_eq!(
            definition.name,
            json_str(json, "name").unwrap_or(""),
            "{} name",
            definition.file
        );
        assert_eq!(
            (definition.type_key.int, definition.type_key.name),
            json_key_tuple(json),
            "{} key",
            definition.file
        );
        assert_eq!(
            definition.raw_parent_file,
            json_str(json, "extends"),
            "{} raw parent",
            definition.name
        );
        assert_eq!(
            definition.runtime_parent,
            runtime_parent_name(&defs, definition.file).as_deref(),
            "{} runtime parent",
            definition.name
        );
        assert_eq!(
            definition.mixins,
            json_string_array(json, "mixins").as_slice(),
            "{} mixins",
            definition.name
        );
        assert_eq!(
            definition.generic,
            json_str(json, "generic"),
            "{} generic",
            definition.name
        );
        assert_eq!(
            definition.generic_pass_through,
            json_str(json, "genericPassThrough"),
            "{} genericPassThrough",
            definition.name
        );
        assert_eq!(
            definition.exports_with_context,
            json_bool_or_default(json, "exportsWithContext", false),
            "{} exportsWithContext",
            definition.name
        );
        assert_eq!(
            definition.abstract_,
            json_bool_or_default(json, "abstract", false),
            "{} abstract",
            definition.name
        );
        assert_eq!(
            definition.cloneable, !definition.abstract_,
            "{} cloneable",
            definition.name
        );

        // The seed JSON is upstream's; a Nuxie `augments` file's fork-band
        // properties (StateTransition.isHold) are not in it.
        let expected_properties = json_runtime_properties(json);
        let upstream_properties = definition
            .properties
            .iter()
            .filter(|property| is_upstream_property(definition, property));
        let actual_property_names = upstream_properties
            .clone()
            .map(|property| property.name.to_owned())
            .collect::<BTreeSet<_>>();
        let expected_property_names = expected_properties.keys().cloned().collect::<BTreeSet<_>>();
        assert_eq!(
            actual_property_names, expected_property_names,
            "{} runtime properties",
            definition.name
        );

        for property in upstream_properties {
            let property_json = expected_properties.get(property.name).unwrap_or_else(|| {
                panic!(
                    "missing JSON property {}.{}",
                    definition.name, property.name
                )
            });
            let label = format!("{}.{}", definition.name, property.name);

            assert_eq!(
                (property.key.int, property.key.name),
                json_key_tuple(property_json),
                "{label} key"
            );
            assert_eq!(
                property
                    .alternates
                    .iter()
                    .map(|key| (key.int, key.name))
                    .collect::<Vec<_>>(),
                json_alternates(property_json),
                "{label} alternates"
            );
            assert_eq!(
                property.declared_type,
                json_str(property_json, "type").unwrap_or(""),
                "{label} type"
            );
            assert_eq!(
                property.runtime_type,
                json_field_kind(property_json),
                "{label} runtime type"
            );
            #[cfg(feature = "schema-metadata")]
            assert_eq!(
                property.description,
                json_str(property_json, "description"),
                "{label} description"
            );
            assert_eq!(
                property.initial_value,
                json_str(property_json, "initialValue"),
                "{label} initialValue"
            );
            assert_eq!(
                property.initial_value_runtime,
                json_str(property_json, "initialValueRuntime"),
                "{label} initialValueRuntime"
            );
            #[cfg(feature = "schema-metadata")]
            assert_eq!(
                property.group,
                json_str(property_json, "group"),
                "{label} group"
            );
            assert_eq!(
                property.nullable,
                json_bool_or_default(property_json, "nullable", false),
                "{label} nullable"
            );
            assert_eq!(
                property.override_set,
                json_bool_or_default(property_json, "overrideSet", false),
                "{label} overrideSet"
            );
            assert_eq!(
                property.override_get,
                json_bool_or_default(property_json, "overrideGet", false),
                "{label} overrideGet"
            );
            assert_eq!(
                property.virtual_,
                json_bool_or_default(property_json, "virtual", false),
                "{label} virtual"
            );
            assert_eq!(
                property.editor_only,
                json_bool_or_default(property_json, "editorOnly", false),
                "{label} editorOnly"
            );
            assert_eq!(
                property.coop,
                json_effective_coop(property_json),
                "{label} coop"
            );
            assert_eq!(
                property.with_rive_tools_only,
                json_bool_or_default(property_json, "withRiveToolsOnly", false),
                "{label} withRiveToolsOnly"
            );
            assert_eq!(
                property.encoded,
                json_bool_or_default(property_json, "encoded", false),
                "{label} encoded"
            );
            assert_eq!(
                property.bindable,
                json_bool_or_default(property_json, "bindable", false),
                "{label} bindable"
            );
            assert_eq!(
                property.animates,
                json_bool_or_default(property_json, "animates", false),
                "{label} animates"
            );
            assert_eq!(
                property.computed,
                json_bool_or_default(property_json, "computed", false),
                "{label} computed"
            );
            #[cfg(feature = "schema-metadata")]
            assert_eq!(
                property.journal,
                json_bool(property_json, "journal"),
                "{label} journal"
            );
            #[cfg(feature = "schema-metadata")]
            assert_eq!(
                property.parentable,
                json_i64(property_json, "parentable"),
                "{label} parentable"
            );
            #[cfg(feature = "schema-metadata")]
            assert_eq!(
                property.records,
                json_bool(property_json, "records"),
                "{label} records"
            );
            assert_eq!(
                property.exports_to_runtime_conditionally,
                json_bool_or_default(property_json, "exportsToRuntimeConditionally", false),
                "{label} exportsToRuntimeConditionally"
            );
            assert_eq!(
                property.pure_virtual,
                json_bool_or_default(property_json, "pureVirtual", false),
                "{label} pureVirtual"
            );
            assert_eq!(
                property.passthrough,
                json_bool_or_default(property_json, "passthrough", false),
                "{label} passthrough"
            );
            assert_eq!(
                property.bitmask_passthrough.map(|bitmask| (
                    bitmask.target,
                    bitmask.bit,
                    bitmask.width
                )),
                json_bitmask_passthrough(property_json),
                "{label} bitmask passthrough"
            );
        }
    }
}

#[test]
fn object_kind_and_type_key_lookup_agree() {
    let artboard = ObjectKind::Artboard.definition();
    assert_eq!(artboard.name, "Artboard");
    assert_eq!(artboard.type_key.int, 1);
    assert_eq!(artboard.rust_variant, "Artboard");
    assert!(artboard.cloneable);

    let by_key = definition_by_type_key(1).expect("Artboard type key exists");
    assert_eq!(by_key.name, "Artboard");
    assert!(by_key.is_a("Component"));
    assert!(by_key.is_a("Drawable"));
    assert!(by_key.is_a("WorldTransformComponent"));

    let component = definition_by_name("Component").expect("Component exists");
    assert_eq!(component.type_key.int, 10);
    assert!(component.abstract_);
    assert!(!component.cloneable);
}

#[test]
fn runtime_color_mixin_is_shared_metadata_not_a_core_type() {
    let defs = schema_defs_json();
    let expected_files = defs
        .iter()
        .filter(|(_, json)| {
            json_bool_or_default(json, "runtime", true)
                && json_bool_or_default(json, "isMixin", false)
                && json_key_fits_u16(json)
        })
        .map(|(file, _)| file.as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        RUNTIME_MIXINS
            .iter()
            .map(|mixin| mixin.file)
            .collect::<BTreeSet<_>>(),
        expected_files
    );
    let mixin = runtime_mixin_by_name("ColorChannels").expect("runtime interface metadata");
    assert_eq!(RUNTIME_MIXINS, &[*mixin]);
    assert!(definition_by_name("ColorChannels").is_none());
    assert!(definition_by_type_key(101).is_none());
    let raw = defs.get(mixin.file).expect("runtime mixin JSON definition");
    assert_eq!(
        mixin.name,
        json_str(raw, "name").expect("runtime mixin JSON name")
    );
    let raw_properties = json_runtime_properties(raw);
    assert_eq!(mixin.properties.len(), raw_properties.len());
    for property in mixin.properties {
        let property_json = raw_properties
            .get(property.name)
            .expect("runtime mixin JSON property");
        assert_eq!(
            (property.key.int, property.key.name),
            json_key_tuple(property_json)
        );
        #[cfg(feature = "schema-metadata")]
        assert_eq!(property.description, json_str(property_json, "description"));
        assert_eq!(
            property.initial_value,
            json_str(property_json, "initialValue")
        );
        assert_eq!(property.runtime_type, FieldKind::Uint);
        assert_eq!(property.declared_type, "uint");
        assert!(property.animates && property.bindable && property.stores_data);
        assert!(!property.deserializes && !property.stores_field);
        let bitmask = property.bitmask_passthrough.expect("host mask view");
        assert!(bitmask.host_provided);
        assert_eq!(
            Some((bitmask.target, bitmask.bit, bitmask.width)),
            json_bitmask_passthrough(property_json)
        );
        assert_eq!(
            core_registry_field_kind_by_property_key(property.key.int),
            Some(CoreRegistryFieldKind::Uint)
        );
        assert_eq!(
            core_registry_setter_field_kind_by_property_key(property.key.int),
            Some(FieldKind::Uint)
        );
        assert_eq!(
            core_registry_getter_field_kind_by_property_key(property.key.int),
            Some(FieldKind::Uint)
        );
        for definition in DEFINITIONS {
            let consumer = matches!(definition.name, "SolidColor" | "GradientStop");
            assert!(!definition.is_a("ColorChannels"));
            assert_eq!(definition.runtime_mixins().contains(&mixin), consumer);
            assert_eq!(
                object_supports_property(definition.type_key.int, property.key.int),
                consumer
            );
            if consumer {
                let (owner, shared) = nux_schema::property_by_key_in_hierarchy(
                    definition.type_key.int,
                    property.key.int,
                )
                .expect("consumer resolves shared mixin property");
                assert_eq!(owner, "ColorChannels");
                assert!(std::ptr::eq(shared, property));
                assert!(definition.property_by_key(property.key.int).is_none());
                assert_eq!(
                    nux_schema::bitmask_passthrough_by_key_in_hierarchy(
                        definition.type_key.int,
                        property.key.int
                    ),
                    Some(bitmask)
                );
            }
        }
    }
}

#[test]
fn bitmask_views_have_registry_field_ids_without_serialized_fields() {
    for property in DEFINITIONS
        .iter()
        .flat_map(|definition| definition.properties)
    {
        if let Some(bitmask) = property.bitmask_passthrough {
            assert!(!bitmask.host_provided);
            assert!(!property.deserializes && !property.stores_field);
            assert_eq!(
                core_registry_field_kind_by_property_key(property.key.int),
                CoreRegistryFieldKind::from_property(property)
            );
        }
    }
}

#[test]
fn inherited_property_lookup_follows_runtime_parent_chain() {
    let artboard = definition_by_name("Artboard").expect("Artboard exists");

    let name = artboard
        .property_by_key_in_hierarchy(4)
        .expect("Artboard inherits Component.name");
    assert_eq!(name.name, "name");
    assert_eq!(name.runtime_type, FieldKind::String);
    assert!(name.deserializes);

    let width = artboard
        .property_by_key_in_hierarchy(7)
        .expect("Artboard inherits LayoutComponent.width");
    assert_eq!(width.name, "width");
    assert_eq!(width.runtime_type, FieldKind::Double);

    let x = artboard
        .property_by_key_in_hierarchy(9)
        .expect("Artboard accepts Node.xArtboard alternate key");
    assert_eq!(x.name, "x");
    assert_eq!(x.key.int, 13);
    assert!(x.alternates.iter().any(|alternate| alternate.int == 9));
}

#[test]
fn passthrough_properties_are_known_but_not_deserialized_fields() {
    let node = definition_by_name("Node").expect("Node exists");
    let computed_world_x = node
        .property_by_key_in_hierarchy(808)
        .expect("computedWorldX exists");

    assert_eq!(computed_world_x.name, "computedWorldX");
    assert_eq!(computed_world_x.runtime_type, FieldKind::Double);
    assert!(computed_world_x.bindable);
    assert!(!computed_world_x.animates);
    assert!(computed_world_x.passthrough);
    assert!(!computed_world_x.deserializes);
    assert!(!computed_world_x.stores_field);
    assert!(computed_world_x.cpp_generates_changed_hook());
    assert!(computed_world_x.cpp_generates_value_setter_body());
    assert!(!computed_world_x.cpp_generates_stored_field_getter_body());
    assert!(computed_world_x.cpp_generates_passthrough_getter_declaration());
    assert!(!computed_world_x.cpp_generates_pure_virtual_value_setter_declaration());
    assert!(!computed_world_x.cpp_generates_encoded_decode_hook());
    assert!(!computed_world_x.cpp_generates_encoded_copy_hook());
    assert!(computed_world_x.cpp_setter_uses_passthrough());
}

#[test]
fn animates_metadata_matches_pinned_seed_surface() {
    let node = definition_by_name("Node").expect("Node exists");
    let x = node.property_by_key(13).expect("Node.x");
    #[cfg(feature = "schema-metadata")]
    assert_eq!(x.group, Some("position"));
    assert!(x.override_get);
    assert!(x.animates);
    assert!(node.property_by_key(14).expect("Node.y").animates);

    let event = definition_by_name("Event").expect("Event exists");
    let trigger = event.property_by_key(395).expect("Event.trigger");
    assert_eq!(trigger.runtime_type, FieldKind::Callback);
    assert!(trigger.animates);

    let component = definition_by_name("Component").expect("Component exists");
    assert!(
        !component
            .property_by_key(4)
            .expect("Component.name")
            .animates
    );
}

#[test]
fn cpp_generated_value_setter_metadata_matches_generator_shapes() {
    let node = definition_by_name("Node").expect("Node exists");
    let x = node.property_by_key(13).expect("Node.x");
    assert!(x.cpp_generates_changed_hook());
    assert!(x.cpp_generates_value_setter_body());
    assert!(x.cpp_generates_stored_field_getter_body());
    assert!(!x.cpp_generates_passthrough_getter_declaration());
    assert!(!x.cpp_generates_pure_virtual_value_setter_declaration());
    assert!(!x.cpp_generates_encoded_decode_hook());
    assert!(!x.cpp_generates_encoded_copy_hook());
    assert!(x.cpp_setter_uses_stored_field());
    assert!(!x.cpp_setter_uses_passthrough());

    let file_asset_contents =
        definition_by_name("FileAssetContents").expect("FileAssetContents exists");
    let bytes = file_asset_contents
        .property_by_key(212)
        .expect("FileAssetContents.bytes");
    assert!(bytes.encoded);
    assert!(!bytes.cpp_generates_changed_hook());
    assert!(!bytes.cpp_generates_value_setter_body());
    assert!(!bytes.cpp_generates_stored_field_getter_body());
    assert!(!bytes.cpp_generates_passthrough_getter_declaration());
    assert!(!bytes.cpp_generates_pure_virtual_value_setter_declaration());
    assert!(bytes.cpp_generates_encoded_decode_hook());
    assert!(bytes.cpp_generates_encoded_copy_hook());

    let custom_property_trigger =
        definition_by_name("CustomPropertyTrigger").expect("CustomPropertyTrigger exists");
    let fire = custom_property_trigger
        .property_by_key(869)
        .expect("CustomPropertyTrigger.fire");
    assert_eq!(fire.runtime_type, FieldKind::Callback);
    assert!(!fire.cpp_generates_changed_hook());
    assert!(!fire.cpp_generates_value_setter_body());
    assert!(!fire.cpp_generates_stored_field_getter_body());
    assert!(!fire.cpp_generates_passthrough_getter_declaration());
    assert!(fire.cpp_generates_pure_virtual_value_setter_declaration());
    assert!(!fire.cpp_generates_encoded_decode_hook());
    assert!(!fire.cpp_generates_encoded_copy_hook());

    let nested_bool = definition_by_name("NestedBool").expect("NestedBool exists");
    let nested_value = nested_bool
        .property_by_key(238)
        .expect("NestedBool.nestedValue");
    assert!(nested_value.pure_virtual);
    assert!(!nested_value.cpp_generates_changed_hook());
    assert!(!nested_value.cpp_generates_value_setter_body());
    assert!(nested_value.cpp_generates_stored_field_getter_body());
    assert!(!nested_value.cpp_generates_passthrough_getter_declaration());
    assert!(nested_value.cpp_generates_pure_virtual_value_setter_declaration());
    assert!(!nested_value.cpp_generates_encoded_decode_hook());
    assert!(!nested_value.cpp_generates_encoded_copy_hook());

    let text = definition_by_name("Text").expect("Text exists");
    let vertical_trim_top = text
        .property_by_key(1027)
        .expect("Text.verticalTrimTopValue");
    assert!(vertical_trim_top.bitmask_passthrough.is_some());
    assert!(!vertical_trim_top.cpp_generates_changed_hook());
    assert!(!vertical_trim_top.cpp_generates_value_setter_body());
    assert!(!vertical_trim_top.cpp_generates_stored_field_getter_body());
    assert!(!vertical_trim_top.cpp_generates_passthrough_getter_declaration());
    assert!(!vertical_trim_top.cpp_generates_pure_virtual_value_setter_declaration());
    assert!(!vertical_trim_top.cpp_generates_encoded_decode_hook());
    assert!(!vertical_trim_top.cpp_generates_encoded_copy_hook());
    assert_eq!(
        vertical_trim_top.cpp_bitmask_passthrough_bitmask_constant(),
        None
    );
    assert_eq!(
        vertical_trim_top.cpp_bitmask_passthrough_bit_offset_constant(),
        Some(0)
    );
    assert_eq!(
        vertical_trim_top.cpp_bitmask_passthrough_field_mask_constant(),
        Some(0xFF)
    );

    let semantic_data = definition_by_name("SemanticData").expect("SemanticData exists");
    let is_expandable = semantic_data
        .property_by_key(989)
        .expect("SemanticData.isExpandable");
    assert_eq!(
        is_expandable.cpp_bitmask_passthrough_bitmask_constant(),
        Some(1)
    );
    assert_eq!(
        is_expandable.cpp_bitmask_passthrough_bit_offset_constant(),
        None
    );
    assert_eq!(
        is_expandable.cpp_bitmask_passthrough_field_mask_constant(),
        None
    );
}

#[test]
fn fitted_text_7_4_metadata_matches_upstream_storage() {
    let text = definition_by_name("Text").expect("Text exists");
    let resize = text.property_by_key(315).expect("fitFontSizeResizesBox");
    assert_eq!(resize.name, "fitFontSizeResizesBox");
    assert_eq!(resize.runtime_type, FieldKind::Bool);
    assert_eq!(resize.initial_value, Some("true"));
    for name in [
        "alignValue",
        "sizingValue",
        "overflowValue",
        "originValue",
        "wrapValue",
        "verticalAlignValue",
        "verticalTrimTopValue",
        "verticalTrimBottomValue",
    ] {
        let property = text
            .properties
            .iter()
            .find(|property| property.name == name)
            .unwrap();
        assert_eq!(property.uint_storage(), Some(UintStorage::Uint8), "{name}");
    }
    let trim = text
        .properties
        .iter()
        .find(|property| property.name == "verticalTrimValue")
        .unwrap();
    assert_eq!(trim.uint_storage(), Some(UintStorage::Uint16));
}

#[test]
fn semantic_check_state_metadata_matches_0d8ca59d_runtime_field() {
    let semantic_data = definition_by_name("SemanticData").expect("SemanticData exists");
    let checked = semantic_data
        .property_by_key(998)
        .expect("SemanticData.isChecked");
    assert_eq!(checked.name, "isChecked");
    assert_eq!(checked.runtime_type, FieldKind::Uint);
    assert_eq!(checked.declared_type, "uint8");
    assert_eq!(checked.uint_storage(), Some(UintStorage::Uint8));
    assert_eq!(
        checked.cpp_bitmask_passthrough_bit_offset_constant(),
        Some(2)
    );
    assert_eq!(
        checked.cpp_bitmask_passthrough_field_mask_constant(),
        Some(0xc)
    );
    let field = checked.bitmask_passthrough.expect("packed check state");
    assert_eq!(field.target, "stateFlags");
    assert_eq!(field.width, 2);
    assert!(checked.bindable);
    assert!(semantic_data.property_by_key(999).is_none());
    assert!(
        !semantic_data
            .properties
            .iter()
            .any(|property| property.name == "isMixed")
    );
    // The reconciled description must explain the current field, not the
    // historical independent isMixed boolean in the immutable public seed.
    #[cfg(feature = "schema-metadata")]
    {
        let description = checked.description.expect("check state description");
        for meaning in ["0=unchecked", "1=checked", "2=mixed"] {
            assert!(description.contains(meaning));
        }
        assert!(!description.contains("isMixed"));
    }
}

#[test]
fn cpp_generator_metadata_matches_pinned_seed_surface() {
    let artboard = definition_by_name("Artboard").expect("Artboard exists");
    assert_eq!(artboard.mixins, &["publishable.json"]);
    assert_eq!(artboard.generic, None);
    assert_eq!(artboard.generic_pass_through, None);
    assert!(!artboard.exports_with_context);

    let straight_vertex = definition_by_name("StraightVertex").expect("StraightVertex exists");
    assert_eq!(straight_vertex.generic, Some("bones/weight.json"));

    let path_vertex = definition_by_name("PathVertex").expect("PathVertex exists");
    assert_eq!(path_vertex.generic_pass_through, Some("bones/weight.json"));

    let cubic_interpolator =
        definition_by_name("CubicInterpolator").expect("CubicInterpolator exists");
    assert!(cubic_interpolator.exports_with_context);

    let file_asset = definition_by_name("FileAsset").expect("FileAsset exists");
    let cdn_uuid = file_asset.property_by_key(359).expect("FileAsset.cdnUuid");
    assert!(!cdn_uuid.coop);
    assert!(!cdn_uuid.editor_only);
    assert!(!cdn_uuid.with_rive_tools_only);

    let file_asset_contents =
        definition_by_name("FileAssetContents").expect("FileAssetContents exists");
    #[cfg(feature = "schema-metadata")]
    {
        let bytes = file_asset_contents
            .property_by_key(212)
            .expect("FileAssetContents.bytes");
        assert_eq!(bytes.description, Some("Byte data of the file."));
        assert_eq!(bytes.records, Some(false));
        assert_eq!(bytes.journal, None);
    }

    let signature = file_asset_contents
        .property_by_key(911)
        .expect("FileAssetContents.signature");
    #[cfg(feature = "schema-metadata")]
    {
        assert_eq!(signature.journal, Some(false));
        assert_eq!(signature.records, None);
    }
    let _ = signature;

    let script_asset = definition_by_name("ScriptAsset").expect("ScriptAsset exists");
    let generator_function_ref = script_asset
        .property_by_key(893)
        .expect("ScriptAsset.generatorFunctionRef");
    assert!(generator_function_ref.exports_to_runtime_conditionally);
    #[cfg(feature = "schema-metadata")]
    assert_eq!(generator_function_ref.journal, Some(false));

    let view_model_instance =
        definition_by_name("ViewModelInstance").expect("ViewModelInstance exists");
    #[cfg(feature = "schema-metadata")]
    assert_eq!(
        view_model_instance
            .property_by_key(566)
            .expect("ViewModelInstance.viewModelId")
            .parentable,
        Some(1)
    );
    let _ = view_model_instance;

    let shape_paint = definition_by_name("ShapePaint").expect("ShapePaint exists");
    assert!(
        shape_paint
            .properties
            .iter()
            .find(|property| property.name == "isVisible")
            .expect("ShapePaint.isVisible")
            .virtual_
    );

    let nested_bool = definition_by_name("NestedBool").expect("NestedBool exists");
    assert!(
        nested_bool
            .property_by_key(238)
            .expect("NestedBool.nestedValue")
            .pure_virtual
    );
}

#[test]
fn stored_field_initializers_match_cpp_member_defaults() {
    let node = definition_by_name("Node").expect("Node exists");
    assert_eq!(
        node.property_by_key(13)
            .expect("Node.x")
            .stored_field_initializer(),
        Some(StoredFieldInitializer::Double(0.0))
    );
    assert_eq!(
        node.property_by_key_in_hierarchy(16)
            .expect("Node.scaleX")
            .stored_field_initializer(),
        Some(StoredFieldInitializer::Double(1.0))
    );

    let component = definition_by_name("Component").expect("Component exists");
    assert_eq!(
        component
            .property_by_key(4)
            .expect("Component.name")
            .stored_field_initializer(),
        Some(StoredFieldInitializer::String(""))
    );
    assert_eq!(
        component
            .property_by_key(5)
            .expect("Component.parentId")
            .stored_field_initializer(),
        Some(StoredFieldInitializer::Uint(0))
    );

    let solid_color = definition_by_name("SolidColor").expect("SolidColor exists");
    assert_eq!(
        solid_color
            .property_by_key(37)
            .expect("SolidColor.colorValue")
            .stored_field_initializer(),
        Some(StoredFieldInitializer::Color(0xFF747474))
    );

    let draw_target = definition_by_name("DrawTarget").expect("DrawTarget exists");
    assert_eq!(
        draw_target
            .property_by_key(119)
            .expect("DrawTarget.drawableId")
            .stored_field_initializer(),
        Some(StoredFieldInitializer::Uint(u64::from(u32::MAX)))
    );

    let data_bind = definition_by_name("DataBind").expect("DataBind exists");
    assert_eq!(
        data_bind
            .property_by_key(586)
            .expect("DataBind.propertyKey")
            .stored_field_initializer(),
        Some(StoredFieldInitializer::Uint(0))
    );

    let focus_data = definition_by_name("FocusData").expect("FocusData exists");
    assert_eq!(
        focus_data
            .property_by_key(953)
            .expect("FocusData.canFocus")
            .stored_field_initializer(),
        None
    );
    assert_eq!(
        focus_data
            .property_by_key(1033)
            .expect("FocusData.focusFlags")
            .stored_field_initializer(),
        Some(StoredFieldInitializer::Uint(7))
    );

    assert_eq!(
        node.property_by_key(808)
            .expect("Node.computedWorldX passthrough")
            .stored_field_initializer(),
        None
    );
}

#[test]
fn uint_storage_width_preserves_alias_semantics() {
    let file_asset = definition_by_name("FileAsset").expect("FileAsset exists");
    let asset_id = file_asset
        .property_by_key(204)
        .expect("FileAsset.assetId exists");
    assert_eq!(asset_id.uint_storage(), Some(UintStorage::Uint32));

    let compact_layout_field = definition_by_name("LayoutSizingStyle")
        .expect("LayoutSizingStyle exists")
        .property_by_key(596)
        .expect("LayoutComponentStyle.displayValue exists");
    assert_eq!(compact_layout_field.declared_type, "uint8");
    assert_eq!(compact_layout_field.runtime_type, FieldKind::Uint);
    assert_eq!(
        compact_layout_field.uint_storage(),
        Some(UintStorage::Uint8)
    );

    for key in [596] {
        assert_eq!(
            core_registry_field_kind_by_property_key(key),
            Some(CoreRegistryFieldKind::Uint)
        );
        assert_eq!(
            core_registry_setter_field_kind_by_property_key(key),
            Some(FieldKind::Uint)
        );
        assert_eq!(
            core_registry_getter_field_kind_by_property_key(key),
            Some(FieldKind::Uint)
        );
    }
}

#[test]
fn core_registry_field_kind_matches_cpp_fallback_families() {
    assert_eq!(
        core_registry_field_kind_by_property_key(5),
        Some(CoreRegistryFieldKind::Uint)
    );
    assert_eq!(
        core_registry_field_kind_by_property_key(4),
        Some(CoreRegistryFieldKind::StringOrBytes)
    );
    assert_eq!(
        core_registry_field_kind_by_property_key(212),
        Some(CoreRegistryFieldKind::StringOrBytes)
    );
    assert_eq!(
        core_registry_field_kind_by_property_key(13),
        Some(CoreRegistryFieldKind::Double)
    );
    assert_eq!(
        core_registry_field_kind_by_property_key(37),
        Some(CoreRegistryFieldKind::Color)
    );
    assert_eq!(
        core_registry_field_kind_by_property_key(245),
        Some(CoreRegistryFieldKind::Bool)
    );
    assert_eq!(
        core_registry_field_kind_by_property_key(1027),
        Some(CoreRegistryFieldKind::Uint)
    );
    assert_eq!(core_registry_field_kind_by_property_key(401), None);
}

#[test]
fn callback_property_keys_match_cpp_registry() {
    assert!(is_callback_property_key(395));
    assert!(is_callback_property_key(401));
    assert!(is_callback_property_key(869));
    assert!(is_callback_property_key(1016));

    assert!(!is_callback_property_key(4));
    assert!(!is_callback_property_key(245));
    assert_eq!(core_registry_field_kind_by_property_key(401), None);
}

#[test]
fn core_registry_setter_field_kind_matches_cpp_setter_families() {
    assert_eq!(
        core_registry_setter_field_kind_by_property_key(5),
        Some(FieldKind::Uint)
    );
    assert_eq!(
        core_registry_setter_field_kind_by_property_key(4),
        Some(FieldKind::String)
    );
    assert_eq!(
        core_registry_setter_field_kind_by_property_key(37),
        Some(FieldKind::Color)
    );
    assert_eq!(
        core_registry_setter_field_kind_by_property_key(245),
        Some(FieldKind::Bool)
    );
    assert_eq!(
        core_registry_setter_field_kind_by_property_key(13),
        Some(FieldKind::Double)
    );
    assert_eq!(
        core_registry_setter_field_kind_by_property_key(401),
        Some(FieldKind::Callback)
    );

    assert_eq!(core_registry_setter_field_kind_by_property_key(212), None);
}

#[test]
fn core_registry_getter_field_kind_matches_cpp_getter_families() {
    assert_eq!(
        core_registry_getter_field_kind_by_property_key(5),
        Some(FieldKind::Uint)
    );
    assert_eq!(
        core_registry_getter_field_kind_by_property_key(4),
        Some(FieldKind::String)
    );
    assert_eq!(
        core_registry_getter_field_kind_by_property_key(37),
        Some(FieldKind::Color)
    );
    assert_eq!(
        core_registry_getter_field_kind_by_property_key(245),
        Some(FieldKind::Bool)
    );
    assert_eq!(
        core_registry_getter_field_kind_by_property_key(13),
        Some(FieldKind::Double)
    );
    assert_eq!(
        core_registry_getter_field_kind_by_property_key(1027),
        Some(FieldKind::Uint)
    );

    for key in (989..=1009).filter(|key| !matches!(key, 998 | 999)) {
        assert_eq!(
            core_registry_getter_field_kind_by_property_key(key),
            Some(FieldKind::Bool)
        );
    }
    assert_eq!(
        core_registry_getter_field_kind_by_property_key(998),
        Some(FieldKind::Uint)
    );
    assert_eq!(core_registry_getter_field_kind_by_property_key(999), None);
    assert_eq!(core_registry_getter_field_kind_by_property_key(401), None);
    assert_eq!(core_registry_getter_field_kind_by_property_key(212), None);
}

#[test]
fn object_supports_property_follows_cpp_registry_semantics() {
    assert!(object_supports_property(1, 4)); // Artboard inherits Component.name.
    assert!(object_supports_property(1, 9)); // Artboard supports Node.xArtboard alternate.
    assert!(object_supports_property(122, 401)); // NestedTrigger.fire callback.

    assert!(!object_supports_property(122, 13)); // NestedTrigger is not a Node transform.
    assert!(!object_supports_property(106, 212)); // Encoded FileAssetContents.bytes payload.
    assert!(!object_supports_property(65_000, 4)); // Unknown object type.
}

/// `make schema` input order: public 9b331962 seed, d4fe runtime reconciliation,
/// then pending text/cache forward overlays. The seed is historical metadata,
/// not the current C++ authority (checked separately in cpp_generated_headers).
/// Nuxie extensions are not upstream metadata and are excluded here.
fn schema_defs_json() -> BTreeMap<String, Value> {
    let root =
        Path::new(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")))
            .join("../../defs");
    let mut defs = read_defs_json(&root.join("upstream-runtime"));
    defs.extend(read_defs_json(&root.join("upstream-reconciliation")));
    defs.extend(read_defs_json(&root.join("upstream-overlay")));
    defs
}

fn is_upstream_definition(definition: &nux_schema::Definition) -> bool {
    !definition.file.starts_with("nuxie/")
}

/// Whether the seed JSON has `property`: every property of an upstream
/// definition but the fork-band ones a Nuxie `augments` file adds.
fn is_upstream_property(
    definition: &nux_schema::Definition,
    property: &nux_schema::Property,
) -> bool {
    is_upstream_definition(definition) && property.key.int < 60000
}

fn read_defs_json(defs_dir: &Path) -> BTreeMap<String, Value> {
    let mut paths = Vec::new();
    collect_json_paths(defs_dir, &mut paths);

    paths
        .into_iter()
        .map(|path| {
            let file = path
                .strip_prefix(defs_dir)
                .unwrap_or_else(|err| panic!("failed to relativize {}: {err}", path.display()))
                .to_string_lossy()
                .replace('\\', "/");
            let contents = std::fs::read_to_string(&path)
                .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
            let json = serde_json::from_str(&contents)
                .unwrap_or_else(|err| panic!("failed to parse {}: {err}", path.display()));
            (file, json)
        })
        .collect()
}

fn collect_json_paths(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", dir.display()))
    {
        let entry = entry.unwrap_or_else(|err| panic!("failed to read dir entry: {err}"));
        let path = entry.path();
        if path.is_dir() {
            collect_json_paths(&path, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
            out.push(path);
        }
    }
}

fn json_runtime_properties(json: &Value) -> BTreeMap<String, &Value> {
    json.get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, property)| {
            json_bool_or_default(property, "runtime", true) && json_key_fits_u16(property)
        })
        .map(|(name, property)| (name.to_owned(), property))
        .collect()
}

fn runtime_parent_name(defs: &BTreeMap<String, Value>, file: &str) -> Option<String> {
    let mut parent_file = json_str(defs.get(file)?, "extends")?;
    loop {
        let parent = defs.get(parent_file)?;
        if json_bool_or_default(parent, "runtime", true) && json_key_fits_u16(parent) {
            return json_str(parent, "name").map(str::to_owned);
        }
        parent_file = json_str(parent, "extends")?;
    }
}

fn json_str<'a>(json: &'a Value, key: &str) -> Option<&'a str> {
    json.get(key).and_then(Value::as_str)
}

fn json_bool(json: &Value, key: &str) -> Option<bool> {
    json.get(key).and_then(Value::as_bool)
}

fn json_bool_or_default(json: &Value, key: &str, default: bool) -> bool {
    json_bool(json, key).unwrap_or(default)
}

fn json_effective_coop(json: &Value) -> bool {
    json_bool(json, "coop").unwrap_or(!json_bool_or_default(json, "editorOnly", false))
}

fn json_u64(json: &Value, key: &str) -> Option<u64> {
    json.get(key).and_then(Value::as_u64)
}

#[cfg(feature = "schema-metadata")]
fn json_i64(json: &Value, key: &str) -> Option<i64> {
    json.get(key).and_then(Value::as_i64)
}

fn json_key_fits_u16(json: &Value) -> bool {
    json_key_int(json).is_some()
}

fn json_key_tuple(json: &Value) -> (u16, &str) {
    let key = json
        .get("key")
        .and_then(Value::as_object)
        .unwrap_or_else(|| panic!("JSON value has no key object: {json:?}"));
    (
        json_key_int(json).expect("key int fits u16"),
        key.get("string")
            .and_then(Value::as_str)
            .expect("key string exists"),
    )
}

fn json_key_int(json: &Value) -> Option<u16> {
    let raw = json
        .get("key")
        .and_then(Value::as_object)?
        .get("int")
        .and_then(Value::as_u64)?;
    u16::try_from(raw).ok()
}

fn json_alternates(json: &Value) -> Vec<(u16, &str)> {
    json.get("key")
        .and_then(Value::as_object)
        .and_then(|key| key.get("alternates"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|alternate| {
            (
                alternate
                    .get("int")
                    .and_then(Value::as_u64)
                    .and_then(|value| u16::try_from(value).ok())
                    .expect("alternate key int fits u16"),
                alternate
                    .get("string")
                    .and_then(Value::as_str)
                    .expect("alternate key string exists"),
            )
        })
        .collect()
}

fn json_string_array<'a>(json: &'a Value, key: &str) -> Vec<&'a str> {
    json.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|value| value.as_str().expect("array entry is a string"))
        .collect()
}

fn json_field_kind(json: &Value) -> FieldKind {
    match json_str(json, "typeRuntime").or_else(|| json_str(json, "type")) {
        Some("bool") => FieldKind::Bool,
        Some("Bytes") => FieldKind::Bytes,
        Some("callback") => FieldKind::Callback,
        Some("Color") => FieldKind::Color,
        Some("double") => FieldKind::Double,
        Some("int") | Some("int16") => FieldKind::Int,
        Some("String") => FieldKind::String,
        Some("uint") | Some("uint8") | Some("uint16") | Some("uint64") | Some("Id")
        | Some("List<Id>") => FieldKind::Uint,
        other => panic!("unsupported JSON runtime field kind {other:?}"),
    }
}

fn json_bitmask_passthrough(json: &Value) -> Option<(&str, u8, u8)> {
    Some((
        json_str(json, "passthroughForBitmask")?,
        u8::try_from(json_u64(json, "passthroughBit")?).expect("passthroughBit fits u8"),
        u8::try_from(json_u64(json, "passthroughBitWidth").unwrap_or(1))
            .expect("passthroughBitWidth fits u8"),
    ))
}

#[test]
fn css_text_definition_has_bindable_non_animating_uint8_properties() {
    let definition = definition_by_type_key(61005).unwrap();
    assert_eq!(definition.name, "TextStyleCssText");
    assert_eq!(definition.runtime_parent, Some("Component"));
    for (key, name) in [(61104, "textTransform"), (61105, "whiteSpace")] {
        let property = definition.property_by_key(key).unwrap();
        assert_eq!(property.name, name);
        assert_eq!(property.uint_storage(), Some(UintStorage::Uint8));
        assert_eq!(
            property.stored_field_initializer(),
            Some(StoredFieldInitializer::Uint(0))
        );
        assert!(property.bindable);
        assert!(!property.animates);
        assert!(object_supports_property(61005, key));
        assert_eq!(
            core_registry_field_kind_by_property_key(key),
            Some(CoreRegistryFieldKind::Uint)
        );
    }
}

#[test]
fn drag_source_definition_matches_schema() {
    let definition = definition_by_type_key(60007).expect("DragSource");
    assert_eq!(definition.name, "DragSource");
    assert_eq!(definition.runtime_parent, Some("Component"));
    let axis = definition.property_by_key(60044).expect("axis");
    assert_eq!(axis.name, "axis");
    assert_eq!(axis.uint_storage(), Some(UintStorage::Uint8));
    assert_eq!(
        axis.stored_field_initializer(),
        Some(StoredFieldInitializer::Uint(0))
    );
    assert!(object_supports_property(60007, 60044));
    assert_eq!(
        core_registry_field_kind_by_property_key(60044),
        Some(CoreRegistryFieldKind::Uint)
    );
    for (key, name) in [(60045, "armedPositive"), (60046, "armedNegative")] {
        let property = definition.property_by_key(key).expect(name);
        assert_eq!(property.name, name);
        assert_eq!(property.runtime_type, FieldKind::Bool);
        assert!(object_supports_property(60007, key));
        assert_eq!(
            core_registry_field_kind_by_property_key(key),
            Some(CoreRegistryFieldKind::Bool)
        );
    }
    let travel = definition.property_by_key(60047).expect("travel");
    assert_eq!(travel.name, "travel");
    assert_eq!(travel.runtime_type, FieldKind::Double);
    assert!(object_supports_property(60007, 60047));
    assert_eq!(
        core_registry_field_kind_by_property_key(60047),
        Some(CoreRegistryFieldKind::Double)
    );
}

#[test]
fn script_input_image_and_video_definitions_match_schema() {
    for (type_key, name, prop_key) in [
        (60008, "ScriptInputImage", 60048),
        (60009, "ScriptInputVideo", 60049),
    ] {
        let definition = definition_by_type_key(type_key).expect(name);
        assert_eq!(definition.name, name);
        assert_eq!(definition.runtime_parent, Some("CustomProperty"));
        let asset_id = definition.property_by_key(prop_key).expect("assetId");
        assert_eq!(asset_id.name, "assetId");
        assert_eq!(asset_id.runtime_type, FieldKind::Uint);
        assert_eq!(asset_id.declared_type, "Id");
        assert_eq!(
            asset_id.stored_field_initializer(),
            Some(StoredFieldInitializer::Uint(u64::from(u32::MAX)))
        );
        assert!(object_supports_property(type_key, prop_key));
        assert_eq!(
            core_registry_field_kind_by_property_key(prop_key),
            Some(CoreRegistryFieldKind::Uint)
        );
    }
}

#[test]
fn scene3d_definitions_match_schema() {
    let scene3d = definition_by_type_key(63100).expect("Scene3d");
    assert_eq!(scene3d.name, "Scene3d");
    assert_eq!(scene3d.runtime_parent, Some("Drawable"));
    assert!(scene3d.is_a("Drawable"));
    assert!(scene3d.is_a("Component"));
    assert!(object_supports_property(63100, 4)); // inherited Component.name

    let script_asset_id = scene3d.property_by_key(63100).expect("scriptAssetId");
    assert_eq!(script_asset_id.name, "scriptAssetId");
    assert_eq!(script_asset_id.declared_type, "Id");
    assert_eq!(script_asset_id.runtime_type, FieldKind::Uint);
    assert!(nux_schema::is_id_property_key(63100));
    assert_eq!(
        script_asset_id.stored_field_initializer(),
        Some(StoredFieldInitializer::Uint(u64::from(u32::MAX)))
    );

    let expected_props: [(u16, &str, FieldKind, StoredFieldInitializer, bool, bool); 8] = [
        (
            63101,
            "paused",
            FieldKind::Bool,
            StoredFieldInitializer::Bool(false),
            true,
            true,
        ),
        (
            63102,
            "timeScale",
            FieldKind::Double,
            StoredFieldInitializer::Double(1.0),
            true,
            true,
        ),
        (
            63103,
            "environmentPreset",
            FieldKind::Uint,
            StoredFieldInitializer::Uint(0),
            true,
            false,
        ),
        (
            63104,
            "exposure",
            FieldKind::Double,
            StoredFieldInitializer::Double(1.0),
            true,
            true,
        ),
        (
            63105,
            "toneMapping",
            FieldKind::Uint,
            StoredFieldInitializer::Uint(0),
            true,
            false,
        ),
        (
            63106,
            "shadowMode",
            FieldKind::Uint,
            StoredFieldInitializer::Uint(0),
            true,
            false,
        ),
        (
            63107,
            "resolutionScale",
            FieldKind::Double,
            StoredFieldInitializer::Double(1.0),
            true,
            false,
        ),
        (
            63108,
            "reduceMotionPolicy",
            FieldKind::Uint,
            StoredFieldInitializer::Uint(0),
            true,
            false,
        ),
    ];
    for (key, name, kind, init, bindable, animates) in expected_props {
        let prop = scene3d.property_by_key(key).expect(name);
        assert_eq!(prop.name, name);
        assert_eq!(prop.runtime_type, kind);
        assert_eq!(prop.stored_field_initializer(), Some(init));
        assert_eq!(prop.bindable, bindable);
        assert_eq!(prop.animates, animates);
        assert!(object_supports_property(63100, key));
        assert_eq!(
            core_registry_field_kind_by_property_key(key),
            CoreRegistryFieldKind::from_field_kind(kind)
        );
    }

    let event_slot = definition_by_type_key(63101).expect("Scene3dEventSlot");
    assert_eq!(event_slot.name, "Scene3dEventSlot");
    assert_eq!(event_slot.runtime_parent, Some("Component"));
    assert!(object_supports_property(63101, 4));
    let payload_kind = event_slot.property_by_key(63110).expect("payloadKind");
    assert_eq!(payload_kind.name, "payloadKind");
    assert_eq!(payload_kind.runtime_type, FieldKind::Uint);
    assert_eq!(
        payload_kind.stored_field_initializer(),
        Some(StoredFieldInitializer::Uint(0))
    );
    assert_eq!(
        core_registry_field_kind_by_property_key(63110),
        Some(CoreRegistryFieldKind::Uint)
    );

    for (type_key, name, prop_key) in [
        (63102, "ScriptInputModel3d", 63111),
        (63103, "ScriptInputMaterial3d", 63112),
    ] {
        let def = definition_by_type_key(type_key).expect(name);
        assert_eq!(def.name, name);
        assert_eq!(def.runtime_parent, Some("CustomProperty"));
        let asset_id = def.property_by_key(prop_key).expect("assetId");
        assert_eq!(asset_id.name, "assetId");
        assert_eq!(asset_id.declared_type, "Id");
        assert_eq!(asset_id.runtime_type, FieldKind::Uint);
        assert!(nux_schema::is_id_property_key(prop_key));
        assert_eq!(
            asset_id.stored_field_initializer(),
            Some(StoredFieldInitializer::Uint(u64::from(u32::MAX)))
        );
        assert!(object_supports_property(type_key, prop_key));
        assert_eq!(
            core_registry_field_kind_by_property_key(prop_key),
            Some(CoreRegistryFieldKind::Uint)
        );
    }
}

#[test]
fn keyframe_haptic_and_haptic_prepare_match_schema() {
    let kf = definition_by_type_key(60010).expect("KeyFrameHaptic");
    assert_eq!(kf.name, "KeyFrameHaptic");
    assert_eq!(kf.runtime_parent, Some("KeyFrame"));
    assert!(kf.is_a("KeyFrame"));
    assert!(object_supports_property(60010, 67)); // inherited KeyFrame.frame
    let dur = kf.property_by_key(60055).expect("durationMs");
    assert_eq!(dur.name, "durationMs");
    assert_eq!(dur.runtime_type, FieldKind::Uint);
    assert_eq!(
        dur.stored_field_initializer(),
        Some(StoredFieldInitializer::Uint(30))
    );
    let intensity = kf.property_by_key(60056).expect("intensity");
    assert_eq!(intensity.name, "intensity");
    assert_eq!(intensity.runtime_type, FieldKind::Double);
    assert_eq!(
        core_registry_field_kind_by_property_key(60055),
        Some(CoreRegistryFieldKind::Uint)
    );
    assert_eq!(
        core_registry_field_kind_by_property_key(60056),
        Some(CoreRegistryFieldKind::Double)
    );

    let layout = definition_by_type_key(61000).expect("LayoutCssStyle");
    let prepare = layout.property_by_key(61114).expect("hapticPrepare");
    assert_eq!(prepare.name, "hapticPrepare");
    assert_eq!(prepare.runtime_type, FieldKind::Bool);
    assert!(object_supports_property(61000, 61114));
    assert_eq!(
        core_registry_field_kind_by_property_key(61114),
        Some(CoreRegistryFieldKind::Bool)
    );
}
