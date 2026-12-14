//! Hand-authored focus and blur files, with an optional FocusData child,
//! shared by the runtime's and the portable ABI's focus tests.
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
    let definition = nux_schema::definition_by_name(type_name).expect("focus-input fixture type");
    definition
        .properties
        .iter()
        .chain(definition.ancestors.iter().flat_map(|ancestor| {
            nux_schema::definition_by_name(ancestor)
                .expect("focus-input fixture ancestor")
                .properties
                .iter()
        }))
        .find(|property| property.name == property_name)
        .expect("focus-input fixture property")
        .key
        .int
}

fn push_object(bytes: &mut Vec<u8>, type_name: &str, body: impl FnOnce(&mut Vec<u8>)) {
    push_var_uint(
        bytes,
        u64::from(
            nux_schema::definition_by_name(type_name)
                .expect("focus-input fixture type")
                .type_key
                .int,
        ),
    );
    body(bytes);
    push_var_uint(bytes, 0);
}

fn push_uint(bytes: &mut Vec<u8>, type_name: &str, property_name: &str, value: u64) {
    push_var_uint(bytes, u64::from(property_key(type_name, property_name)));
    push_var_uint(bytes, value);
}

fn push_f32(bytes: &mut Vec<u8>, type_name: &str, property_name: &str, value: f32) {
    push_var_uint(bytes, u64::from(property_key(type_name, property_name)));
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_string(bytes: &mut Vec<u8>, kind: &str, property: &str, value: &str) {
    push_var_uint(bytes, u64::from(property_key(kind, property)));
    push_var_uint(bytes, value.len() as u64);
    bytes.extend_from_slice(value.as_bytes());
}

pub fn focus_events(include_focus_data: bool) -> Vec<u8> {
    let mut bytes = b"RIVE".to_vec();
    for value in [7, 0, 9658, 0] {
        push_var_uint(&mut bytes, value);
    }
    push_object(&mut bytes, "Backboard", |_| {});
    push_object(&mut bytes, "Artboard", |bytes| {
        push_f32(bytes, "Artboard", "width", 100.0);
        push_f32(bytes, "Artboard", "height", 100.0);
    });
    push_object(&mut bytes, "Node", |bytes| {
        push_uint(bytes, "Component", "parentId", 0);
    });
    // Keep event IDs identical when removing FocusData from the file.
    for name in ["focus_arrived", "focus_left"] {
        push_object(&mut bytes, "Event", |bytes| {
            push_string(bytes, "Component", "name", name);
        });
    }
    if include_focus_data {
        push_object(&mut bytes, "FocusData", |bytes| {
            push_uint(bytes, "Component", "parentId", 1);
            push_uint(bytes, "FocusData", "focusFlags", 7);
            push_uint(bytes, "FocusData", "edgeBehaviorValue", 0);
        });
    }
    push_object(&mut bytes, "StateMachine", |_| {});
    for (kind, event) in [(13, 2), (14, 3)] {
        push_object(&mut bytes, "StateMachineListenerSingle", |bytes| {
            push_uint(bytes, "StateMachineListener", "targetId", 1);
            push_uint(
                bytes,
                "StateMachineListenerSingle",
                "listenerTypeValue",
                kind,
            );
        });
        push_object(&mut bytes, "ListenerFireEvent", |bytes| {
            push_uint(bytes, "ListenerFireEvent", "eventId", event);
        });
    }
    bytes
}

pub fn key_moves_focus() -> Vec<u8> {
    let mut bytes = b"RIVE".to_vec();
    for value in [7, 0, 9658, 0] {
        push_var_uint(&mut bytes, value);
    }
    push_object(&mut bytes, "Backboard", |_| {});
    push_object(&mut bytes, "Artboard", |_| {});
    // Two sibling nodes, IDs 1 and 2, each with its own FocusData child.
    for _ in 0..2 {
        push_object(&mut bytes, "Node", |bytes| {
            push_uint(bytes, "Component", "parentId", 0);
        });
    }
    for parent in [1, 2] {
        push_object(&mut bytes, "FocusData", |bytes| {
            push_uint(bytes, "Component", "parentId", parent);
            push_uint(bytes, "FocusData", "focusFlags", 7);
        });
    }
    // Event IDs 5 and 6 identify which node received focus.
    for name in ["first_focused", "second_focused"] {
        push_object(&mut bytes, "Event", |bytes| {
            push_string(bytes, "Component", "name", name);
        });
    }
    push_object(&mut bytes, "StateMachine", |_| {});
    for (target, event) in [(1, 5), (2, 6)] {
        push_object(&mut bytes, "StateMachineListenerSingle", |bytes| {
            push_uint(bytes, "StateMachineListener", "targetId", target);
            push_uint(bytes, "StateMachineListenerSingle", "listenerTypeValue", 13);
        });
        push_object(&mut bytes, "ListenerFireEvent", |bytes| {
            push_uint(bytes, "ListenerFireEvent", "eventId", event);
        });
    }
    push_object(&mut bytes, "StateMachineListenerSingle", |bytes| {
        push_uint(bytes, "StateMachineListener", "targetId", 1);
        push_uint(bytes, "StateMachineListenerSingle", "listenerTypeValue", 15);
    });
    push_object(&mut bytes, "FocusActionTarget", |bytes| {
        push_uint(bytes, "FocusActionTarget", "targetId", 2);
    });
    push_object(&mut bytes, "ListenerInputTypeKeyboard", |_| {});
    push_object(&mut bytes, "KeyboardInput", |bytes| {
        push_uint(bytes, "KeyboardInput", "keyType", 65);
        push_uint(bytes, "KeyboardInput", "keyPhase", 1);
    });
    bytes
}

/// A single line text field (object 1, named "Field", empty) set in `font`,
/// that can take focus and is a semantic text field. A text listener on it
/// fires `change` (object 5) `fires` times, and a keyboard listener on
/// Backspace, pressed or held with no modifiers, fires it once.
pub fn text_field_listeners(font: &[u8], fires: usize) -> Vec<u8> {
    let mut bytes = b"RIVE".to_vec();
    for value in [7, 0, 9658, 0] {
        push_var_uint(&mut bytes, value);
    }
    push_object(&mut bytes, "Backboard", |_| {});
    push_object(&mut bytes, "FontAsset", |bytes| {
        push_uint(bytes, "FontAsset", "assetId", 0);
    });
    push_object(&mut bytes, "FileAssetContents", |bytes| {
        push_var_uint(bytes, u64::from(property_key("FileAssetContents", "bytes")));
        push_var_uint(bytes, font.len() as u64);
        bytes.extend_from_slice(font);
    });
    push_object(&mut bytes, "Artboard", |bytes| {
        push_f32(bytes, "Artboard", "width", 200.0);
        push_f32(bytes, "Artboard", "height", 100.0);
    });
    push_object(&mut bytes, "TextInput", |bytes| {
        push_uint(bytes, "Component", "parentId", 0);
        push_string(bytes, "Component", "name", "Field");
        push_string(bytes, "TextInput", "text", "");
        // A bool is one byte, as a var uint below 128 is.
        push_uint(bytes, "TextInput", "multiline", 0);
    });
    push_object(&mut bytes, "TextStylePaint", |bytes| {
        push_uint(bytes, "Component", "parentId", 1);
        push_uint(bytes, "TextStyle", "fontAssetId", 0);
        push_f32(bytes, "TextStyle", "fontSize", 16.0);
    });
    push_object(&mut bytes, "FocusData", |bytes| {
        push_uint(bytes, "Component", "parentId", 1);
        push_uint(bytes, "FocusData", "focusFlags", 7);
    });
    push_object(&mut bytes, "SemanticData", |bytes| {
        push_uint(bytes, "Component", "parentId", 1);
        push_uint(bytes, "SemanticData", "role", 6);
    });
    push_object(&mut bytes, "Event", |bytes| {
        push_uint(bytes, "Component", "parentId", 0);
        push_string(bytes, "Component", "name", "change");
    });
    push_object(&mut bytes, "StateMachine", |_| {});
    push_object(&mut bytes, "StateMachineListenerSingle", |bytes| {
        push_uint(bytes, "StateMachineListener", "targetId", 1);
        push_uint(bytes, "StateMachineListenerSingle", "listenerTypeValue", 8);
    });
    for _ in 0..fires {
        push_object(&mut bytes, "ListenerFireEvent", |bytes| {
            push_uint(bytes, "ListenerFireEvent", "eventId", 5);
        });
    }
    push_object(&mut bytes, "StateMachineListenerSingle", |bytes| {
        push_uint(bytes, "StateMachineListener", "targetId", 1);
        push_uint(bytes, "StateMachineListenerSingle", "listenerTypeValue", 15);
    });
    push_object(&mut bytes, "ListenerInputTypeKeyboard", |_| {});
    push_object(&mut bytes, "KeyboardInput", |bytes| {
        // Backspace, as `Key::BACKSPACE` numbers it.
        push_uint(bytes, "KeyboardInput", "keyType", 259);
        push_uint(bytes, "KeyboardInput", "keyPhase", 3);
    });
    push_object(&mut bytes, "ListenerFireEvent", |bytes| {
        push_uint(bytes, "ListenerFireEvent", "eventId", 5);
    });
    bytes
}
