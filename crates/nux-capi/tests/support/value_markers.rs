fn push_var_uint(bytes: &mut Vec<u8>, mut value: u64) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        bytes.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn property_key(type_name: &str, property_name: &str) -> u16 {
    let definition = nux_schema::definition_by_name(type_name).unwrap();
    std::iter::once(definition.name)
        .chain(definition.ancestors.iter().copied())
        .filter_map(nux_schema::definition_by_name)
        .flat_map(|owner| owner.properties)
        .find(|property| property.name == property_name)
        .unwrap()
        .key
        .int
}

fn object(bytes: &mut Vec<u8>, type_name: &str, properties: impl FnOnce(&mut Vec<u8>)) {
    push_var_uint(
        bytes,
        u64::from(
            nux_schema::definition_by_name(type_name)
                .unwrap()
                .type_key
                .int,
        ),
    );
    properties(bytes);
    push_var_uint(bytes, 0);
}

fn uint(bytes: &mut Vec<u8>, type_name: &str, name: &str, value: u64) {
    push_var_uint(bytes, u64::from(property_key(type_name, name)));
    push_var_uint(bytes, value);
}

fn string(bytes: &mut Vec<u8>, type_name: &str, name: &str, value: &str) {
    push_var_uint(bytes, u64::from(property_key(type_name, name)));
    push_var_uint(bytes, value.len() as u64);
    bytes.extend_from_slice(value.as_bytes());
}

fn values() -> Vec<u8> {
    let mut b = b"RIVE".to_vec();
    for v in [7, 0, 3593, 0] {
        push_var_uint(&mut b, v);
    }
    object(&mut b, "Backboard", |_| {});
    object(&mut b, "ViewModel", |b| {
        string(b, "ViewModel", "name", "Values")
    });
    for (kind, name) in [
        ("Number", "n"),
        ("Boolean", "n_set"),
        ("Boolean", "b"),
        ("Boolean", "b_set"),
        ("Color", "c"),
        ("Boolean", "c_set"),
        ("String", "text"),
    ] {
        let kind = format!("ViewModelProperty{kind}");
        object(&mut b, &kind, |b| string(b, &kind, "name", name));
    }
    object(&mut b, "DataEnumCustom", |b| {
        string(b, "DataEnumCustom", "name", "Options")
    });
    for key in ["first", "second"] {
        object(&mut b, "DataEnumValue", |b| {
            string(b, "DataEnumValue", "key", key);
            string(b, "DataEnumValue", "value", key);
        });
    }
    object(&mut b, "ViewModelPropertyEnumCustom", |b| {
        string(b, "ViewModelPropertyEnumCustom", "name", "choice");
        uint(b, "ViewModelPropertyEnumCustom", "enumId", 0);
    });
    object(&mut b, "ViewModelPropertyBoolean", |b| {
        string(b, "ViewModelPropertyBoolean", "name", "choice_set")
    });
    object(&mut b, "ViewModelInstance", |b| {
        uint(b, "ViewModelInstance", "viewModelId", 0)
    });
    for (i, kind) in [
        "Number", "Boolean", "Boolean", "Boolean", "Color", "Boolean", "String", "Enum", "Boolean",
    ]
    .iter()
    .enumerate()
    {
        let kind = format!("ViewModelInstance{kind}");
        object(&mut b, &kind, |b| {
            uint(b, &kind, "viewModelPropertyId", i as u64)
        });
    }
    b
}

fn blob(bytes: &mut Vec<u8>, kind: &str, name: &str, value: &[u8]) {
    push_var_uint(bytes, u64::from(property_key(kind, name)));
    push_var_uint(bytes, value.len() as u64);
    bytes.extend_from_slice(value);
}
fn float(bytes: &mut Vec<u8>, kind: &str, name: &str, value: f32) {
    push_var_uint(bytes, u64::from(property_key(kind, name)));
    bytes.extend_from_slice(&value.to_le_bytes());
}
#[derive(Clone, Copy)]
#[allow(
    dead_code,
    reason = "shared by unit and integration tests with different listener cases"
)]
pub enum Action {
    Number(f32),
    Text(&'static str),
    Marker(bool),
    Script,
}
fn binding(
    b: &mut Vec<u8>,
    kind: &str,
    property: &str,
    source: u8,
    converter: Option<u64>,
    flags: u64,
) {
    object(b, "DataBindContext", |b| {
        uint(
            b,
            "DataBind",
            "propertyKey",
            u64::from(property_key(kind, property)),
        );
        blob(b, "DataBindContext", "sourcePathIds", &[0, source]);
        if let Some(id) = converter {
            uint(b, "DataBind", "converterId", id);
        }
        uint(b, "DataBind", "flags", flags);
    });
}
pub fn fixture(script: Option<&[u8]>, actions: &[Action], input: bool) -> Vec<u8> {
    fixture_input(script, actions, input, false)
}

pub fn text_input_fixture() -> Vec<u8> {
    fixture_input(None, &[], true, true)
}

#[cfg(feature = "scripting")]
pub fn fixture_with_value_rules_module(script: &[u8], module: &[u8]) -> Vec<u8> {
    fixture_input_with_module(Some(script), &[Action::Script], false, false, Some(module))
}

fn fixture_input(script: Option<&[u8]>, actions: &[Action], input: bool, text: bool) -> Vec<u8> {
    fixture_input_with_module(script, actions, input, text, None)
}

fn fixture_input_with_module(
    script: Option<&[u8]>,
    actions: &[Action],
    input: bool,
    text: bool,
    module: Option<&[u8]>,
) -> Vec<u8> {
    let mut b = values();
    object(&mut b, "ViewModel", |b| {
        string(b, "ViewModel", "name", "Aux");
        uint(b, "ViewModel", "viewModelType", 2);
    });
    object(&mut b, "ViewModelInstance", |b| {
        uint(b, "ViewModelInstance", "viewModelId", 1);
    });
    object(&mut b, "DataConverterToString", |_| {});
    object(&mut b, "DataConverterToNumber", |_| {});
    if let Some(script) = script {
        object(&mut b, "ScriptAsset", |b| {
            uint(b, "ScriptAsset", "assetId", 0);
            string(b, "ScriptAsset", "name", "MarkerWrites");
        });
        object(&mut b, "FileAssetContents", |b| {
            blob(b, "FileAssetContents", "bytes", script)
        });
    }
    if let Some(module) = module {
        object(&mut b, "ScriptAsset", |b| {
            uint(b, "ScriptAsset", "assetId", 1);
            string(b, "ScriptAsset", "name", "value_rules");
            uint(b, "ScriptAsset", "isModule", 1);
        });
        object(&mut b, "FileAssetContents", |b| {
            blob(b, "FileAssetContents", "bytes", module)
        });
    }
    if input {
        object(&mut b, "FontAsset", |b| uint(b, "FontAsset", "assetId", 7));
        object(&mut b, "FileAssetContents", |b| {
            blob(
                b,
                "FileAssetContents",
                "bytes",
                include_bytes!("../../../../fixtures/fonts/roboto-input.ttf"),
            )
        });
    }
    object(&mut b, "Artboard", |b| {
        uint(b, "Artboard", "viewModelId", 0);
        float(b, "Artboard", "width", 240.0);
        float(b, "Artboard", "height", 100.0);
    });
    object(&mut b, "Shape", |b| uint(b, "Component", "parentId", 0)); // 1
    object(&mut b, "Rectangle", |b| {
        uint(b, "Component", "parentId", 1);
        float(b, "ParametricPath", "width", 200.0);
        float(b, "ParametricPath", "height", 60.0);
    }); // 2
    object(&mut b, "SemanticData", |b| {
        uint(b, "Component", "parentId", 1);
        uint(b, "SemanticData", "role", if input { 6 } else { 7 });
        string(b, "SemanticData", "label", "marker");
    }); // 3
    binding(&mut b, "SemanticData", "label", 1, Some(0), 0);
    if input {
        object(&mut b, "TextInput", |b| {
            uint(b, "Component", "parentId", 1);
            string(b, "Component", "name", "editable");
            string(b, "TextInput", "text", if text { "" } else { "0" });
        }); // 4
        let source = if text { 6 } else { 0 };
        binding(&mut b, "TextInput", "text", source, (!text).then_some(0), 0);
        binding(&mut b, "TextInput", "text", source, (!text).then_some(1), 1);
        object(&mut b, "FocusData", |b| {
            uint(b, "Component", "parentId", 4);
            uint(b, "FocusData", "focusFlags", 7);
        });
        object(&mut b, "TextStylePaint", |b| {
            uint(b, "Component", "parentId", 4);
            uint(b, "TextStyle", "fontAssetId", u64::from(script.is_some()));
            float(b, "TextStyle", "fontSize", 24.0);
        });
    }
    object(&mut b, "StateMachine", |b| {
        string(b, "StateMachine", "name", "Main")
    });
    object(&mut b, "StateMachineListenerSingle", |b| {
        uint(b, "StateMachineListener", "targetId", 1);
        uint(b, "StateMachineListenerSingle", "listenerTypeValue", 2);
    });
    for action in actions {
        match action {
            Action::Number(value) => {
                object(&mut b, "BindablePropertyNumber", |b| {
                    float(b, "BindablePropertyNumber", "propertyValue", *value)
                });
                binding(
                    &mut b,
                    "BindablePropertyNumber",
                    "propertyValue",
                    0,
                    None,
                    1,
                );
                object(&mut b, "ListenerViewModelChange", |_| {});
            }
            Action::Text(value) => {
                object(&mut b, "BindablePropertyString", |b| {
                    string(b, "BindablePropertyString", "propertyValue", value)
                });
                binding(
                    &mut b,
                    "BindablePropertyString",
                    "propertyValue",
                    6,
                    None,
                    1,
                );
                object(&mut b, "ListenerViewModelChange", |_| {});
            }
            Action::Marker(value) => {
                object(&mut b, "BindablePropertyBoolean", |b| {
                    uint(
                        b,
                        "BindablePropertyBoolean",
                        "propertyValue",
                        u64::from(*value),
                    )
                });
                binding(
                    &mut b,
                    "BindablePropertyBoolean",
                    "propertyValue",
                    1,
                    None,
                    1,
                );
                object(&mut b, "ListenerViewModelChange", |_| {});
            }
            Action::Script => object(&mut b, "ScriptedListenerAction", |b| {
                uint(b, "ScriptedListenerAction", "scriptAssetId", 0)
            }),
        }
    }
    if input {
        object(&mut b, "StateMachineListenerSingle", |b| {
            uint(b, "StateMachineListener", "targetId", 4);
            uint(b, "StateMachineListenerSingle", "listenerTypeValue", 8);
        });
    }
    b
}

#[cfg(feature = "scripting")]
pub fn occurrences(script: &[u8]) -> Vec<u8> {
    occurrences_bound(script, 1)
}

pub fn occurrences_values(script: &[u8]) -> Vec<u8> {
    occurrences_bound(script, 0)
}

fn occurrences_bound(script: &[u8], label_source: u8) -> Vec<u8> {
    let mut b = values();
    object(&mut b, "ViewModel", |b| {
        string(b, "ViewModel", "name", "Root")
    });
    object(&mut b, "ViewModelPropertyList", |b| {
        string(b, "ViewModelPropertyList", "name", "rows")
    });
    object(&mut b, "ViewModelInstance", |b| {
        uint(b, "ViewModelInstance", "viewModelId", 1)
    });
    object(&mut b, "ViewModelInstanceList", |b| {
        uint(b, "ViewModelInstanceList", "viewModelPropertyId", 0)
    });
    object(&mut b, "ViewModelInstanceListItem", |b| {
        uint(b, "ViewModelInstanceListItem", "viewModelId", 0);
        uint(b, "ViewModelInstanceListItem", "viewModelInstanceId", 0);
    });
    object(&mut b, "ScriptAsset", |b| {
        uint(b, "ScriptAsset", "assetId", 0);
        string(b, "ScriptAsset", "name", "OccurrenceWrites");
    });
    object(&mut b, "FileAssetContents", |b| {
        blob(b, "FileAssetContents", "bytes", script)
    });
    object(&mut b, "DataConverterToString", |_| {});
    object(&mut b, "Artboard", |b| {
        uint(b, "Artboard", "viewModelId", 0);
        float(b, "Artboard", "width", 60.0);
        float(b, "Artboard", "height", 30.0);
    });
    object(&mut b, "Shape", |b| uint(b, "Component", "parentId", 0));
    object(&mut b, "Rectangle", |b| {
        uint(b, "Component", "parentId", 1);
        float(b, "ParametricPath", "width", 50.0);
        float(b, "ParametricPath", "height", 20.0);
    });
    object(&mut b, "SemanticData", |b| {
        uint(b, "Component", "parentId", 1);
        uint(b, "SemanticData", "role", 7);
    });
    binding(&mut b, "SemanticData", "label", label_source, Some(0), 0);
    object(&mut b, "Fill", |b| uint(b, "Component", "parentId", 1));
    object(&mut b, "SolidColor", |b| {
        uint(b, "Component", "parentId", 4);
        push_var_uint(b, u64::from(property_key("SolidColor", "colorValue")));
        b.extend_from_slice(&0xff336699_u32.to_le_bytes());
    });
    object(&mut b, "StateMachine", |b| {
        string(b, "StateMachine", "name", "Child")
    });
    object(&mut b, "StateMachineListenerSingle", |b| {
        uint(b, "StateMachineListener", "targetId", 1);
        uint(b, "StateMachineListenerSingle", "listenerTypeValue", 2);
    });
    object(&mut b, "ScriptedListenerAction", |b| {
        uint(b, "ScriptedListenerAction", "scriptAssetId", 0);
    });
    object(&mut b, "Artboard", |b| {
        uint(b, "Artboard", "viewModelId", 1);
        float(b, "Artboard", "width", 200.0);
        float(b, "Artboard", "height", 60.0);
    });
    object(&mut b, "NestedArtboard", |b| {
        uint(b, "Component", "parentId", 0);
        uint(b, "NestedArtboard", "artboardId", 0);
        float(b, "Node", "x", 100.0);
    }); // 1
    object(&mut b, "ViewModelInstance", |b| {
        uint(b, "Component", "parentId", 1);
        uint(b, "ViewModelInstance", "viewModelId", 0);
    }); // 2
    for (i, kind) in [
        "Number", "Boolean", "Boolean", "Boolean", "Color", "Boolean", "String", "Enum", "Boolean",
    ]
    .iter()
    .enumerate()
    {
        let kind = format!("ViewModelInstance{kind}");
        object(&mut b, &kind, |b| {
            uint(b, "Component", "parentId", 2);
            uint(b, &kind, "viewModelPropertyId", i as u64);
        });
    } // 3..11
    object(&mut b, "NestedStateMachine", |b| {
        uint(b, "Component", "parentId", 1);
        uint(b, "NestedStateMachine", "animationId", 0);
    }); // 12
    object(&mut b, "ArtboardComponentList", |b| {
        uint(b, "Component", "parentId", 0);
    }); // 13
    object(&mut b, "DataBindContext", |b| {
        uint(
            b,
            "DataBind",
            "propertyKey",
            u64::from(property_key("ArtboardComponentList", "listSource")),
        );
        blob(b, "DataBindContext", "sourcePathIds", &[1, 0]);
    });
    object(&mut b, "StateMachine", |b| {
        string(b, "StateMachine", "name", "Root")
    });
    b
}

#[allow(dead_code, reason = "shared fixture module used by several test files")]
pub fn list_fixture() -> Vec<u8> {
    let mut b = values();
    object(&mut b, "ViewModel", |b| {
        string(b, "ViewModel", "name", "Container")
    });
    object(&mut b, "ViewModelPropertyList", |b| {
        string(b, "ViewModelPropertyList", "name", "rows")
    });
    object(&mut b, "ViewModelInstance", |b| {
        uint(b, "ViewModelInstance", "viewModelId", 1)
    });
    object(&mut b, "ViewModelInstanceList", |b| {
        uint(b, "ViewModelInstanceList", "viewModelPropertyId", 0)
    });
    object(&mut b, "ViewModelInstanceListItem", |b| {
        uint(b, "ViewModelInstanceListItem", "viewModelId", 0);
        uint(b, "ViewModelInstanceListItem", "viewModelInstanceId", 0);
    });
    object(&mut b, "Artboard", |b| {
        uint(b, "Artboard", "viewModelId", 0)
    });
    b
}

/// The first advance mounts 41 rows with 101 leaves each, crossing the
/// scene-artboard bound while the view-model graph stays small and unchanged.
pub fn quiet_scene_growth() -> Vec<u8> {
    quiet_scene_growth_impl(false)
}

pub fn quiet_scene_growth_with_marker() -> Vec<u8> {
    quiet_scene_growth_impl(true)
}

fn quiet_scene_growth_impl(with_marker: bool) -> Vec<u8> {
    let mut b = b"RIVE".to_vec();
    for value in [7, 0, 3593, 0] {
        push_var_uint(&mut b, value);
    }
    object(&mut b, "Backboard", |_| {});
    object(&mut b, "ViewModel", |b| {
        string(b, "ViewModel", "name", "Row")
    });
    object(&mut b, "ViewModelPropertyNumber", |b| {
        string(b, "ViewModelPropertyNumber", "name", "n")
    });
    if with_marker {
        object(&mut b, "ViewModelPropertyBoolean", |b| {
            string(b, "ViewModelPropertyBoolean", "name", "n_set")
        });
    }
    for _ in 0..41 {
        object(&mut b, "ViewModelInstance", |b| {
            uint(b, "ViewModelInstance", "viewModelId", 0)
        });
        object(&mut b, "ViewModelInstanceNumber", |b| {
            uint(b, "ViewModelInstanceNumber", "viewModelPropertyId", 0)
        });
        if with_marker {
            object(&mut b, "ViewModelInstanceBoolean", |b| {
                uint(b, "ViewModelInstanceBoolean", "viewModelPropertyId", 1)
            });
        }
    }
    object(&mut b, "ViewModel", |b| {
        string(b, "ViewModel", "name", "Root")
    });
    object(&mut b, "ViewModelPropertyList", |b| {
        string(b, "ViewModelPropertyList", "name", "rows")
    });
    object(&mut b, "ViewModelInstance", |b| {
        uint(b, "ViewModelInstance", "viewModelId", 1)
    });
    object(&mut b, "ViewModelInstanceList", |b| {
        uint(b, "ViewModelInstanceList", "viewModelPropertyId", 0)
    });
    for index in 0..41 {
        object(&mut b, "ViewModelInstanceListItem", |b| {
            uint(b, "ViewModelInstanceListItem", "viewModelId", 0);
            uint(b, "ViewModelInstanceListItem", "viewModelInstanceId", index);
        });
    }
    object(&mut b, "Artboard", |b| {
        string(b, "Component", "name", "Leaf");
        float(b, "Artboard", "width", 1.0);
        float(b, "Artboard", "height", 1.0);
    });
    object(&mut b, "Artboard", |b| {
        string(b, "Component", "name", "Row");
        uint(b, "Artboard", "viewModelId", 0);
        float(b, "Artboard", "width", 10.0);
        float(b, "Artboard", "height", 10.0);
    });
    for _ in 0..101 {
        object(&mut b, "NestedArtboard", |b| {
            uint(b, "Component", "parentId", 0);
            uint(b, "NestedArtboard", "artboardId", 0);
        });
    }
    object(&mut b, "Artboard", |b| {
        string(b, "Component", "name", "Root");
        uint(b, "Artboard", "viewModelId", 1);
        float(b, "Artboard", "width", 100.0);
        float(b, "Artboard", "height", 100.0);
    });
    object(&mut b, "ArtboardComponentList", |b| {
        uint(b, "Component", "parentId", 0);
    });
    object(&mut b, "DataBindContext", |b| {
        uint(
            b,
            "DataBind",
            "propertyKey",
            u64::from(property_key("ArtboardComponentList", "listSource")),
        );
        blob(b, "DataBindContext", "sourcePathIds", &[1, 0]);
    });
    object(&mut b, "StateMachine", |b| {
        string(b, "StateMachine", "name", "Main")
    });
    b
}

/// Root (model 2) holds `items`: three Item (model 0) records x, y and z, each
/// with a string `text` and a boolean `on` (x starts on). The reference
/// properties `x`, `y` and `z` point at the same records as the list. `valid`
/// (false at first) and `items_errors` (ErrorEntry, model 1) receive a rule
/// group's output, `holes` lists x and then a null item, and `shuffled` lists
/// the same records in the order z, x, y.
#[allow(dead_code, reason = "shared fixture module used by several test files")]
pub fn item_list_fixture() -> Vec<u8> {
    let mut b = b"RIVE".to_vec();
    for v in [7, 0, 3593, 0] {
        push_var_uint(&mut b, v);
    }
    object(&mut b, "Backboard", |_| {});
    object(&mut b, "ViewModel", |b| {
        string(b, "ViewModel", "name", "Item")
    });
    object(&mut b, "ViewModelPropertyString", |b| {
        string(b, "ViewModelPropertyString", "name", "text")
    });
    object(&mut b, "ViewModelPropertyBoolean", |b| {
        string(b, "ViewModelPropertyBoolean", "name", "on")
    });
    for (text, on) in [("x", 1), ("y", 0), ("z", 0)] {
        object(&mut b, "ViewModelInstance", |b| {
            uint(b, "ViewModelInstance", "viewModelId", 0)
        });
        object(&mut b, "ViewModelInstanceString", |b| {
            uint(b, "ViewModelInstanceString", "viewModelPropertyId", 0);
            string(b, "ViewModelInstanceString", "propertyValue", text);
        });
        object(&mut b, "ViewModelInstanceBoolean", |b| {
            uint(b, "ViewModelInstanceBoolean", "viewModelPropertyId", 1);
            uint(b, "ViewModelInstanceBoolean", "propertyValue", on);
        });
    }
    object(&mut b, "ViewModel", |b| {
        string(b, "ViewModel", "name", "ErrorEntry")
    });
    for name in ["code", "message"] {
        object(&mut b, "ViewModelPropertyString", |b| {
            string(b, "ViewModelPropertyString", "name", name)
        });
    }
    object(&mut b, "ViewModelInstance", |b| {
        uint(b, "ViewModelInstance", "viewModelId", 1)
    });
    for index in [0, 1] {
        object(&mut b, "ViewModelInstanceString", |b| {
            uint(b, "ViewModelInstanceString", "viewModelPropertyId", index)
        });
    }
    object(&mut b, "ViewModel", |b| {
        string(b, "ViewModel", "name", "Root")
    });
    object(&mut b, "ViewModelPropertyList", |b| {
        string(b, "ViewModelPropertyList", "name", "items")
    }); // 0
    for name in ["x", "y", "z"] {
        object(&mut b, "ViewModelPropertyViewModel", |b| {
            string(b, "ViewModelPropertyViewModel", "name", name);
            uint(b, "ViewModelPropertyViewModel", "viewModelReferenceId", 0);
        });
    } // 1..3
    object(&mut b, "ViewModelPropertyBoolean", |b| {
        string(b, "ViewModelPropertyBoolean", "name", "valid")
    }); // 4
    for name in ["items_errors", "holes", "shuffled"] {
        object(&mut b, "ViewModelPropertyList", |b| {
            string(b, "ViewModelPropertyList", "name", name)
        });
    } // 5, 6, 7
    object(&mut b, "ViewModelInstance", |b| {
        uint(b, "ViewModelInstance", "viewModelId", 2)
    });
    let list = |b: &mut Vec<u8>, property: u64, instances: &[u64]| {
        object(b, "ViewModelInstanceList", |b| {
            uint(b, "ViewModelInstanceList", "viewModelPropertyId", property)
        });
        for &instance in instances {
            object(b, "ViewModelInstanceListItem", |b| {
                uint(b, "ViewModelInstanceListItem", "viewModelId", 0);
                uint(
                    b,
                    "ViewModelInstanceListItem",
                    "viewModelInstanceId",
                    instance,
                );
            });
        }
    };
    list(&mut b, 0, &[0, 1, 2]);
    for instance in 0..3 {
        object(&mut b, "ViewModelInstanceViewModel", |b| {
            uint(
                b,
                "ViewModelInstanceViewModel",
                "viewModelPropertyId",
                instance + 1,
            );
            uint(b, "ViewModelInstanceViewModel", "propertyValue", instance);
        });
    }
    object(&mut b, "ViewModelInstanceBoolean", |b| {
        uint(b, "ViewModelInstanceBoolean", "viewModelPropertyId", 4)
    });
    list(&mut b, 5, &[]);
    // Instance 9 does not exist, so the second item stays null.
    list(&mut b, 6, &[0, 9]);
    list(&mut b, 7, &[2, 0, 1]);
    b
}
