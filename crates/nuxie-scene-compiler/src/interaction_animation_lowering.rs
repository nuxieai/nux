use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::animation_lowering::{
    SceneAnimationEvent, SceneAnimationEventStringProperty, SceneAnimationKeyFrame,
    SceneAnimationLowering, SceneAnimationLoweringDiagnostic, SceneAnimationMixBehavior,
    SceneAnimationProperty, SceneAnimationPropertyTrack, SceneAnimationTarget,
    SceneAnimationTargetRole, SceneAnimationTrack, SceneAnimationTree, SceneAnimationValueType,
    SceneAuthoredPressTarget, SceneGeneratedPropertyOwner, SceneDataConverter, SceneDataConverterKind, SceneLayerState,
    SceneLayerStateBase, SceneLinearAnimation, SceneListenerBooleanValue,
    SceneMachineListenerAction, SceneMachineListenerType, SceneStateMachine,
    SceneStateMachineInput, SceneStateMachineLayer, SceneStateMachineListener,
    SceneStateTransition, SceneStateTransitionCondition, SceneTransitionTimeMode,
    SceneViewModelChangeGuard, SceneViewModelPropertyRef,
};
use crate::document_lowering::{document_node_kind, DocumentRow, DocumentSource};
use crate::{
    flatten_style_value, pressable_state_style, SceneView, PRESSABLE_STYLE_BACKGROUND_COLOR_PATH,
    PRESSABLE_STYLE_BORDER_COLOR_PATH, PRESSABLE_STYLE_OPACITY_PATH,
    PRESSABLE_STYLE_TEXT_COLOR_PATH,
};

const ARTBOARD_KIND: &str = "artboard";
const VIEW_KIND: &str = "view";
const INTERACTION_TREE_KIND: &str = "interaction_tree";
const INTERACTION_KIND: &str = "interaction";
const INTERACTION_ACTION_KIND: &str = "interaction_action";

pub const GENERATED_HOST_INTERACTION_EVENT_NAME: &str = "Nuxie Interaction";
const GENERATED_NESTED_DISPATCH_MACHINE_NAME: &str = "Generated Nuxie Nested Dispatch";
pub const GENERATED_COMPONENT_PRESS_MACHINE_NAME: &str = "Generated Nuxie Component Press";
const CANONICAL_COMPONENT_INTERACTION_PROPS: [&str; 3] = ["hovered", "pressed", "focused"];

/// Semantic event identity shared by document lowering and the editor app
/// layer that resolves the event back to its authored ProjectDO action.
pub fn generated_host_interaction_event_id(target_node_id: &str, trigger_name: &str) -> String {
    format!(
        "generated.nuxieInteraction.{}.{}.event",
        generated_id_part(target_node_id),
        generated_id_part(trigger_name),
    )
}

/// Adds the state machines implied by canonical ProjectDO interactions to
/// document-shaped animation lowering.
///
/// These machines are live-run behavior owned by the document, not a compiler
/// compatibility graph. Both retained editor mounting and cold `.riv`
/// publication consume the same typed records after this seam.
pub fn append_generated_journey_animation_machines(
    source: &DocumentSource<'_>,
    lowering: &mut SceneAnimationLowering,
) {
    append_generated_journey_animation_machines_with_scene_views(source, &[], lowering);
}

/// Variant used by full document lowering, where the resolved ordinary scene
/// views provide the exact base paint/opacity values that a generated
/// Pressable machine must restore after a pointer state ends.
pub fn append_generated_journey_animation_machines_with_scene_views(
    source: &DocumentSource<'_>,
    scene_views: &[SceneView],
    lowering: &mut SceneAnimationLowering,
) {
    let authored_machines = lowering.animation_trees.iter()
        .flat_map(|tree|tree.state_machines.iter().map(|machine|machine.node_id.clone()))
        .collect::<HashSet<_>>();
    append_generated_pressable_visual_machines(source, scene_views, lowering);
    append_generated_project_interactions(source, lowering);
    append_generated_press_focus(scene_views, lowering);
    append_generated_component_press_machines(source, scene_views, lowering);
    compose_generated_list_item_machines(source, &authored_machines, lowering);
    append_generated_list_item_handlers(source, scene_views, lowering);
    append_generated_text_input_dispatch(source, scene_views, lowering);
    append_generated_nested_dispatch_machines(source, scene_views, lowering);
    compose_generated_list_item_machines(source, &authored_machines, lowering);
    for owner in &mut lowering.generated_property_owners {
        if let Some((machine, order)) = lowering.animation_trees.iter()
            .filter(|tree| tree.artboard_id.as_deref() == Some(owner.artboard_id.as_str()))
            .flat_map(|tree| &tree.state_machines)
            .find_map(|machine| machine.layers.iter().position(|layer| layer.node_id == owner.layer_id)
                .map(|order| (machine, order))) {
            owner.machine_id = machine.node_id.clone();
            owner.layer_order = order;
        }
    }
}

/// Upstream TextInput pointer handling focuses its FocusData child, but key/text
/// delivery requires listener registrations in the playing state machine.
/// Files authored through the HTML bridge already carry these listeners; direct
/// document publication must supply only the missing registrations.
fn append_generated_text_input_dispatch(source: &DocumentSource<'_>, views: &[SceneView], lowering: &mut SceneAnimationLowering) {
    let components = source.rows.iter().copied().filter(|row| row_kind(*row) == ARTBOARD_KIND
        && row_data(*row).and_then(|data| data.get("isComponent")).and_then(Value::as_bool) == Some(true))
        .map(|row| row.id).collect::<HashSet<_>>();
    let screen_artboards = source.rows.iter().copied().filter(|row| row_kind(*row) == ARTBOARD_KIND
        && row_data(*row).and_then(|data| data.get("isComponent")).and_then(Value::as_bool) != Some(true))
        .map(|row| row.id).collect::<HashSet<_>>();
    for view in views.iter().filter(|view| view.visible != Some(false)
        && crate::rive_scene::rive_scene_is_text_input_component(view.component_type.as_deref())) {
        let index = lowering.animation_trees.iter()
            .position(|tree| tree.artboard_id.as_deref() == Some(&view.artboard_id))
            .unwrap_or_else(|| {
                lowering.animation_trees.push(SceneAnimationTree {
                    joysticks: Vec::new(),
                    node_id: format!("{}::animation_tree", view.artboard_id),
                    artboard_id: Some(view.artboard_id.clone()),
                    default_state_machine_id: None, linear_animations: vec![], events: vec![],
                    state_machines: vec![], rig_constraints: Vec::new(), data_binds: vec![],
                });
                lowering.animation_trees.len() - 1
            });
        let tree = &mut lowering.animation_trees[index];
        let nested = components.contains(view.artboard_id.as_str());
        if nested && tree.state_machines.is_empty() && !tree.linear_animations.is_empty() {
            if !lowering.diagnostics.iter().any(|d| d.code == "animation.nested_dispatch.linear_animation_conflict"
                && d.node_id == tree.node_id) {
                push_error(&mut lowering.diagnostics, "animation.nested_dispatch.linear_animation_conflict",
                    &tree.node_id, format!("$.document.nodes[{}].id", tree.node_id),
                    "A component root timeline has no default screen player to compose with nested text input dispatch.");
            }
            continue;
        }
        for kind in [SceneMachineListenerType::Keyboard, SceneMachineListenerType::TextInput] {
            let target = SceneAnimationTarget::View {
                node_id: view.node_id.clone(), role: SceneAnimationTargetRole::TextInput,
            };
            let selected = if nested {
                tree.state_machines.iter().position(|machine| machine.instantiate_on_nested_occurrence)
            } else {
                match tree.default_state_machine_id.as_ref() {
                    Some(id) => tree.state_machines.iter().position(|machine| &machine.node_id == id),
                    None => (!tree.state_machines.is_empty()).then_some(0),
                }
            };
            let registered = tree.state_machines.iter().enumerate()
                .filter(|(index, machine)| if nested { machine.instantiate_on_nested_occurrence } else { Some(*index) == selected })
                .any(|(_, machine)| machine.listeners.iter().any(|listener| {
                    listener.target == target && (listener.listener_type == kind
                        || (kind == SceneMachineListenerType::Keyboard
                            && matches!(listener.listener_type, SceneMachineListenerType::KeyDown | SceneMachineListenerType::KeyUp)))
                }));
            if registered { continue; }
            let label = if kind == SceneMachineListenerType::Keyboard { "keyboard" } else { "textInput" };
            let listener = SceneStateMachineListener {
                listener_id: format!("generated.nativeInput.{}.{}", generated_id_part(&view.node_id), label),
                name: None, target, listener_type: kind, actions: vec![],
            };
            if let Some(index) = selected {
                tree.state_machines[index].listeners.push(listener);
            } else if nested || tree.default_state_machine_id.is_none() {
                let mut machine = generated_host_interaction_machine(&view.artboard_id, listener, true);
                if screen_artboards.contains(view.artboard_id.as_str()) {
                    compose_root_timeline_playback(tree, &mut machine);
                }
                tree.state_machines.push(machine);
            }
        }
    }
}

/// The id prefix of the press focus `append_generated_press_focus` gives a
/// focusable view.
const GENERATED_PRESS_FOCUS_PREFIX: &str = "generated.pressFocus.";

/// Whether `listener` is the compiler's generated press focus: the id
/// `append_generated_press_focus` writes, and its one `FocusTarget` action.
/// It lowers on the tree of the artboard its view draws on, so a unit's own
/// tree holds a moved view's. An authored listener is never one, whatever
/// its actions.
pub fn is_generated_press_focus(listener: &SceneStateMachineListener) -> bool {
    listener.listener_id.starts_with(GENERATED_PRESS_FOCUS_PREFIX)
        && matches!(listener.actions.as_slice(), [SceneMachineListenerAction::FocusTarget { .. }])
}

/// HTML focusability is resolved once by document lowering. TextInput already
/// takes pointer focus in its native listener; other eligible elements need an action.
fn append_generated_press_focus(views: &[SceneView], lowering: &mut SceneAnimationLowering) {
    for view in views.iter().filter(|view| view.focusable
        && !crate::rive_scene::rive_scene_is_text_input_component(view.component_type.as_deref())) {
        let id = format!("{GENERATED_PRESS_FOCUS_PREFIX}{}", generated_id_part(&view.node_id));
        let listener = SceneStateMachineListener {
            listener_id: id.clone(), name: None,
            target: SceneAnimationTarget::View { node_id: view.node_id.clone(), role: SceneAnimationTargetRole::Shape },
            listener_type: SceneMachineListenerType::Down,
            actions: vec![SceneMachineListenerAction::FocusTarget { action_id: format!("{id}.focus") }],
        };
        let index = lowering.animation_trees.iter().position(|tree| tree.artboard_id.as_deref() == Some(&view.artboard_id))
            .unwrap_or_else(|| {
                lowering.animation_trees.push(SceneAnimationTree {
                    joysticks: Vec::new(),
                    node_id: format!("{}::animation_tree", view.artboard_id), artboard_id: Some(view.artboard_id.clone()),
                    default_state_machine_id: None, linear_animations: vec![], events: vec![], state_machines: vec![], rig_constraints: Vec::new(), data_binds: vec![],
                });
                lowering.animation_trees.len() - 1
            });
        let tree = &mut lowering.animation_trees[index];
        let selected = match tree.default_state_machine_id.as_ref() {
            Some(id) => tree.state_machines.iter().position(|machine| &machine.node_id == id),
            None => (!tree.state_machines.is_empty()).then_some(0),
        };
        if let Some(index) = selected {
            tree.state_machines[index].listeners.push(listener);
        } else if tree.default_state_machine_id.is_none() {
            tree.state_machines.push(generated_host_interaction_machine(&view.artboard_id, listener, true));
        }

    }
}

/// A native component list starts exactly one machine (the selected default,
/// otherwise machine zero). Compiler-owned interaction layers must participate
/// in that same machine; other authored machines remain independent choices.
fn compose_generated_list_item_machines(
    source: &DocumentSource<'_>,
    authored_machines: &HashSet<String>,
    lowering: &mut SceneAnimationLowering,
) {
    let item_artboards = source.rows.iter().filter(|row| {
        row.data.pointer("/view/type").and_then(Value::as_str) == Some("Projection")
            && row.data.pointer("/view/kind").and_then(Value::as_str) == Some("List")
    }).map(|row|crate::document_lowering::generated_list_item_artboard_id(row.id)).collect::<HashSet<_>>();
    for tree in &mut lowering.animation_trees {
        if !tree.artboard_id.as_ref().is_some_and(|id|item_artboards.contains(id)) { continue; }
        let selected = match tree.default_state_machine_id.as_ref() {
            Some(id) => tree.state_machines.iter().position(|machine| &machine.node_id == id),
            None => (!tree.state_machines.is_empty()).then_some(0),
        };
        let Some(selected) = selected else { continue; }; // Invalid explicit selectors remain diagnostics.
        let selected_id = tree.state_machines[selected].node_id.clone();
        let mut generated = Vec::new();
        tree.state_machines.retain(|machine| {
            if machine.node_id == selected_id || authored_machines.contains(&machine.node_id) { true }
            else { generated.push(machine.clone()); false }
        });
        let selected = tree.state_machines.iter_mut().find(|machine|machine.node_id == selected_id).unwrap();
        let mut input_names = selected.inputs.iter().map(|input| match input {
            SceneStateMachineInput::Number {name,..} | SceneStateMachineInput::Boolean {name,..}
                | SceneStateMachineInput::Trigger {name,..} => name.clone(),
        }).collect::<HashSet<_>>();
        for mut machine in generated {
            for input in &mut machine.inputs {
                let id = input.input_id().to_owned();
                let name = match input {
                    SceneStateMachineInput::Number {name,..} | SceneStateMachineInput::Boolean {name,..}
                        | SceneStateMachineInput::Trigger {name,..} => name,
                };
                if !input_names.insert(name.clone()) {
                    let base = format!("{name} ({id})");
                    *name = base.clone();
                    let mut suffix = 2;
                    while !input_names.insert(name.clone()) { *name = format!("{base} {suffix}"); suffix += 1; }
                }
            }
            selected.inputs.extend(machine.inputs);
            selected.listeners.extend(machine.listeners);
            selected.layers.extend(machine.layers);
            selected.instantiate_on_nested_occurrence |= machine.instantiate_on_nested_occurrence;
        }
    }
}

/// Listeners written on a list's body run once per item: they become the
/// listeners of the list item’s selected native machine, evaluated with that
/// item's data. A listener-only machine is generated when none is authored.
/// The events the body declares for them to fire (a repeated tag's emits)
/// are the item artboard's.
fn append_generated_list_item_handlers(
    source: &DocumentSource<'_>,
    scene_views: &[SceneView],
    lowering: &mut SceneAnimationLowering,
) {
    let mut occupied_ids = lowering
        .animation_trees
        .iter()
        .flat_map(animation_tree_semantic_ids)
        .collect::<HashSet<_>>();
    // Events the authored machines declare. The item machines generated
    // here declare none, so one read serves every list.
    let event_names = crate::animation_lowering::NestedEventNames::of(&lowering.animation_trees);
    for row in source.rows.iter().copied() {
        let Some(view) = row.data.get("view") else {
            continue;
        };
        if view.get("type").and_then(Value::as_str) != Some("Projection")
            || view.get("kind").and_then(Value::as_str) != Some("List")
        {
            continue;
        }
        let body = |key: &str| {
            view.pointer("/body/nodes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|node| node.get(key).and_then(Value::as_array))
                .flatten()
                .cloned()
                .collect::<Vec<_>>()
        };
        let listeners = body("listeners");
        if listeners.is_empty() {
            continue;
        }
        let item_events = body("events");
        let item_artboard = crate::document_lowering::generated_list_item_artboard_id(row.id);
        // A list that did not lower has no item artboard to play them.
        if !scene_views
            .iter()
            .any(|view| view.artboard_id == item_artboard)
        {
            continue;
        }
        let base = format!(
            "generated.nuxieListItemHandlers.{}",
            generated_id_part(&item_artboard)
        );
        let existing = lowering
            .animation_trees
            .iter()
            .position(|tree| tree.artboard_id.as_deref() == Some(item_artboard.as_str()));
        let selected = existing.and_then(|index| {
            let tree = &lowering.animation_trees[index];
            match tree.default_state_machine_id.as_ref() {
                Some(id) => tree.state_machines.iter().position(|machine| &machine.node_id == id),
                None => (!tree.state_machines.is_empty()).then_some(0),
            }
        });
        let input_kinds = existing.zip(selected).map(|(tree,machine)| {
            lowering.animation_trees[tree].state_machines[machine].inputs.iter()
                .map(|input|(input.input_id().to_owned(),crate::animation_lowering::input_kind(input))).collect()
        }).unwrap_or_default();
        let mut declared_events: HashSet<String> = existing.map(|tree|lowering.animation_trees[tree].events.iter()
            .map(|event|event.event_id.clone()).collect()).unwrap_or_default();
        let data = serde_json::json!({ "kind": "state_machine", "listeners": listeners, "events": item_events });
        let machine_row = DocumentRow {
            id: &base,
            parent_id: None,
            order_key: None,
            kind: Some("state_machine"),
            node_type: Some("state_machine"),
            name: None,
            data: &data,
        };
        let mut semantic_ids = HashSet::new();
        let events = crate::animation_lowering::lower_machine_events(
            &machine_row,
            &mut semantic_ids,
            &mut lowering.diagnostics,
        );
        declared_events.extend(events.iter().map(|event| event.event_id.clone()));
        let listeners = crate::animation_lowering::lower_machine_listeners(
            &machine_row,
            &input_kinds,
            &declared_events,
            &lowering.view_models,
            &mut semantic_ids,
            &mut lowering.diagnostics,
        );
        let mut machine = SceneStateMachine {
            node_id: base.clone(),
            name: Some("Generated List Item Handlers".to_string()),
            instantiate_on_nested_occurrence: true,
            inputs: Vec::new(),
            listeners,
            layers: vec![SceneStateMachineLayer {
                node_id: format!("{base}.layer"),
                name: Some("List Item Handlers".to_string()),
                states: vec![
                    generated_state_base(format!("{base}.entry"), false),
                    generated_any_state(format!("{base}.any")),
                    generated_exit_state(format!("{base}.exit")),
                ],
                transitions: Vec::new(),
            }],
        };
        let mut generated_ids = if selected.is_some() {
            machine.listeners.iter().flat_map(listener_semantic_ids).collect::<Vec<_>>()
        } else { state_machine_semantic_ids(&machine).collect::<Vec<_>>() };
        generated_ids.extend(events.iter().map(|event| event.event_id.clone()));
        if let Some(collision) = generated_ids
            .iter()
            .find(|id| occupied_ids.contains(id.as_str()))
        {
            push_error(
                &mut lowering.diagnostics,
                "animation.list_item_handlers.identity_collision",
                row.id,
                format!("$.document.nodes[{}].data.view.body", row.id),
                format!(
                    "Generated handlers for list '{}' collide with animation identity '{collision}'.",
                    row.id
                ),
            );
            continue;
        }
        occupied_ids.extend(generated_ids);
        // A handler on a repeated component tag hears the component's
        // event on its copy: a nested event listener, named from the
        // component's machine.
        event_names.resolve(&mut machine, &mut lowering.diagnostics);
        let index = match existing {
            Some(index) => index,
            None => {
                lowering.animation_trees.push(SceneAnimationTree {
                    joysticks: Vec::new(),
                    node_id: format!("{item_artboard}::animation_tree"),
                    artboard_id: Some(item_artboard.clone()),
                    default_state_machine_id: None,
                    linear_animations: Vec::new(),
                    events: Vec::new(),
                    state_machines: Vec::new(),
                    rig_constraints: Vec::new(),
                    data_binds: Vec::new(),
                });
                lowering.animation_trees.len() - 1
            }
        };
        lowering.animation_trees[index].events.extend(events);
        if let Some(selected) = selected {
            lowering.animation_trees[index].state_machines[selected].listeners.extend(machine.listeners);
        } else {
            lowering.animation_trees[index].state_machines.push(machine);
        }
    }
}

fn append_generated_component_press_machines(
    source: &DocumentSource<'_>,
    scene_views: &[SceneView],
    lowering: &mut SceneAnimationLowering,
) {
    let rows_by_id = source
        .rows
        .iter()
        .copied()
        .map(|row| (row.id, row))
        .collect::<HashMap<_, _>>();
    let mut children_by_parent_id = HashMap::<&str, Vec<DocumentRow<'_>>>::new();
    for row in source.rows.iter().copied() {
        if let Some(parent_id) = row.parent_id {
            children_by_parent_id
                .entry(parent_id)
                .or_default()
                .push(row);
        }
    }
    for children in children_by_parent_id.values_mut() {
        children.sort_by(compare_rows);
    }

    let defaults_by_artboard = lowering
        .artboard_view_model_defaults
        .iter()
        .map(|assignment| (assignment.artboard_id.as_str(), &assignment.defaults))
        .collect::<HashMap<_, _>>();
    let models_by_id = lowering
        .view_models
        .iter()
        .map(|model| (model.node_id.as_str(), model))
        .collect::<HashMap<_, _>>();
    let mut occupied_ids = lowering
        .animation_trees
        .iter()
        .flat_map(animation_tree_semantic_ids)
        .chain(
            lowering
                .converters
                .iter()
                .map(|converter| converter.node_id.clone()),
        )
        .collect::<HashSet<_>>();

    let mut component_artboards = source
        .rows
        .iter()
        .copied()
        .filter(|row| {
            row_kind(*row) == ARTBOARD_KIND
                && row_data(*row)
                    .and_then(|data| data.get("isComponent"))
                    .and_then(Value::as_bool)
                    == Some(true)
        })
        .collect::<Vec<_>>();
    component_artboards.sort_by(compare_rows);

    for artboard in component_artboards {
        let Some(component_props) = row_data(artboard)
            .and_then(|data| data.get("componentProps"))
            .and_then(Value::as_object)
        else {
            continue;
        };
        let declared_interactions = CANONICAL_COMPONENT_INTERACTION_PROPS
            .into_iter()
            .filter(|name| component_props.contains_key(*name))
            .collect::<Vec<_>>();
        if declared_interactions.is_empty() {
            continue;
        }
        if declared_interactions.iter().any(|name| {
            component_props.get(*name).is_none_or(|declaration| {
                declaration.get("type").and_then(Value::as_str) != Some("boolean")
                    || declaration.get("engineOwned").and_then(Value::as_bool) != Some(true)
                    || declaration.get("defaultValue").and_then(Value::as_bool) == Some(true)
            })
        }) {
            // Declaration lowering owns the typed diagnostic. Never generate
            // behavior from a declaration that failed that mirror.
            continue;
        }

        let disabled_declared = component_props.contains_key("disabled");
        if disabled_declared
            && component_props.get("disabled").is_none_or(|declaration| {
                declaration.get("type").and_then(Value::as_str) != Some("boolean")
                    || declaration.get("engineOwned").is_some()
            })
        {
            continue;
        }

        let Some(defaults) = defaults_by_artboard.get(artboard.id).copied() else {
            push_error(
                &mut lowering.diagnostics,
                "animation.component_press.viewmodel_unresolved",
                artboard.id,
                format!("$.document.nodes[{}].data.viewModelDefaults", artboard.id),
                "Component interaction props require an artboard default ViewModel.",
            );
            continue;
        };
        let Some(model) = models_by_id
            .get(defaults.view_model_node_id.as_str())
            .copied()
        else {
            push_error(
                &mut lowering.diagnostics,
                "animation.component_press.viewmodel_unresolved",
                artboard.id,
                format!("$.document.nodes[{}].data.viewModelDefaults", artboard.id),
                "Component interaction props require a resolvable artboard default ViewModel.",
            );
            continue;
        };
        let resolve_boolean = |name: &str| {
            model
                .boolean_properties
                .iter()
                .find(|property| property.name == name)
                .map(|property| SceneViewModelPropertyRef {
                    view_model_node_id: model.node_id.clone(),
                    view_model_path_ids: vec![model.view_model_path_id],
                    property_id: property.property_id,
                    kind: crate::animation_lowering::SceneViewModelPropertyKind::Boolean,
                })
        };
        let mut interaction_refs = HashMap::<&str, SceneViewModelPropertyRef>::new();
        let mut missing_property = None;
        for name in &declared_interactions {
            match resolve_boolean(name) {
                Some(source) => {
                    interaction_refs.insert(*name, source);
                }
                None => missing_property = Some(*name),
            }
        }
        let disabled_ref = disabled_declared
            .then(|| resolve_boolean("disabled"))
            .flatten();
        if let Some(name) = missing_property
            .or_else(|| (disabled_declared && disabled_ref.is_none()).then_some("disabled"))
        {
            push_error(
                &mut lowering.diagnostics,
                "animation.component_press.property_unresolved",
                artboard.id,
                format!("$.document.nodes[{}].data.componentProps.{name}", artboard.id),
                format!(
                    "Component press property '{name}' must resolve to a Boolean on the artboard default ViewModel."
                ),
            );
            continue;
        }

        let view_tree_ids = children_by_parent_id
            .get(artboard.id)
            .into_iter()
            .flatten()
            .filter(|row| row_kind(**row) == "view_tree")
            .map(|row| row.id)
            .collect::<HashSet<_>>();
        let hit_target = view_tree_ids
            .iter()
            .flat_map(|view_tree_id| {
                children_by_parent_id
                    .get(view_tree_id)
                    .into_iter()
                    .flatten()
                    .copied()
            })
            .filter(|row| row_kind(*row) == VIEW_KIND)
            .filter(|row| {
                row_data(*row)
                    .and_then(|data| data.get("viewKind"))
                    .and_then(Value::as_str)
                    != Some("component")
            })
            .filter(|row| !view_or_ancestor_hidden(row.id, &rows_by_id) && !view_disabled(*row))
            .filter(|row| {
                scene_views.iter().any(|view| {
                    view.artboard_id == artboard.id
                        && view
                            .view_node_id
                            .as_deref()
                            .unwrap_or(view.node_id.as_str())
                            == row.id
                        && scene_view_has_primary_pointer_hit_shape(view)
                })
            })
            .min_by(compare_rows)
            .map(|row| row.id.to_string());
        let Some(hit_target) = hit_target else {
            push_error(
                &mut lowering.diagnostics,
                "animation.component_press.hit_target_missing",
                artboard.id,
                format!("$.document.nodes[{}].data.componentProps", artboard.id),
                "Component interaction props require an enabled retained root View hit target.",
            );
            continue;
        };

        let guard = disabled_ref.map(|disabled_source| SceneViewModelChangeGuard {
            disabled_source,
            boolean_not_converter_id: format!(
                "generated.nuxieComponentPress.{}.disabled.not",
                generated_id_part(artboard.id)
            ),
        });
        if let Some(guard) = &guard {
            if occupied_ids.contains(&guard.boolean_not_converter_id) {
                push_error(
                    &mut lowering.diagnostics,
                    "animation.component_press.identity_collision",
                    artboard.id,
                    format!(
                        "$.document.nodes[{}].data.componentProps.disabled",
                        artboard.id
                    ),
                    format!(
                        "Generated component press guard collides with converter identity '{}'.",
                        guard.boolean_not_converter_id
                    ),
                );
                continue;
            }
        }
        let machine = generated_component_press_machine(
            artboard.id,
            &hit_target,
            &interaction_refs,
            guard.as_ref(),
        );
        let generated_ids = state_machine_semantic_ids(&machine).collect::<Vec<_>>();
        if let Some(collision) = generated_ids
            .iter()
            .find(|id| occupied_ids.contains(id.as_str()))
        {
            push_error(
                &mut lowering.diagnostics,
                "animation.component_press.identity_collision",
                artboard.id,
                format!("$.document.nodes[{}].data.componentProps", artboard.id),
                format!(
                    "Generated component press machine collides with animation identity '{collision}'."
                ),
            );
            continue;
        }

        let tree_index = lowering
            .animation_trees
            .iter()
            .position(|tree| tree.artboard_id.as_deref() == Some(artboard.id));
        let tree_index = if let Some(index) = tree_index {
            index
        } else {
            let tree_id = format!("{}::animation_tree", artboard.id);
            if occupied_ids.contains(&tree_id) {
                push_error(
                    &mut lowering.diagnostics,
                    "animation.component_press.identity_collision",
                    artboard.id,
                    format!("$.document.nodes[{}].data.componentProps", artboard.id),
                    format!(
                        "Generated component press cannot create animation tree '{tree_id}' because that identity is occupied."
                    ),
                );
                continue;
            }
            occupied_ids.insert(tree_id.clone());
            lowering.animation_trees.push(SceneAnimationTree {
                joysticks: Vec::new(),
                node_id: tree_id,
                artboard_id: Some(artboard.id.to_string()),
                default_state_machine_id: None,
                linear_animations: Vec::new(),
                events: Vec::new(),
                state_machines: Vec::new(),
                rig_constraints: Vec::new(),
                data_binds: Vec::new(),
            });
            lowering.animation_trees.len() - 1
        };
        if let Some(guard) = guard {
            occupied_ids.insert(guard.boolean_not_converter_id.clone());
            lowering.converters.push(SceneDataConverter {
                node_id: guard.boolean_not_converter_id,
                output_type: Some(crate::animation_lowering::SceneConverterOutputType::Boolean),
                kind: SceneDataConverterKind::BooleanNot,
            });
        }
        occupied_ids.extend(generated_ids);
        lowering.animation_trees[tree_index]
            .state_machines
            .push(machine);
    }
}

fn generated_component_press_machine(
    artboard_id: &str,
    hit_target: &str,
    interaction_refs: &HashMap<&str, SceneViewModelPropertyRef>,
    guard: Option<&SceneViewModelChangeGuard>,
) -> SceneStateMachine {
    let base = format!(
        "generated.nuxieComponentPress.{}",
        generated_id_part(artboard_id)
    );
    let target = || SceneAnimationTarget::View {
        node_id: hit_target.to_string(),
        role: SceneAnimationTargetRole::Shape,
    };
    let action =
        |event: &str, name: &str, value: bool| SceneMachineListenerAction::ViewModelChange {
            action_id: format!("{base}.listener.{event}.{name}"),
            source: interaction_refs[name].clone(),
            value: crate::animation_lowering::SceneViewModelChangeValue::Boolean(value),
            guard: value.then(|| guard.cloned()).flatten(),
        };
    let mut listeners = Vec::new();
    if interaction_refs.contains_key("hovered") {
        listeners.push(SceneStateMachineListener {
            listener_id: format!("{base}.listener.enter"),
            name: None,
            target: target(),
            listener_type: SceneMachineListenerType::Enter,
            actions: vec![action("enter", "hovered", true)],
        });
    }
    let mut exit_actions = Vec::new();
    if interaction_refs.contains_key("hovered") {
        exit_actions.push(action("exit", "hovered", false));
    }
    if interaction_refs.contains_key("pressed") {
        exit_actions.push(action("exit", "pressed", false));
    }
    if !exit_actions.is_empty() {
        listeners.push(SceneStateMachineListener {
            listener_id: format!("{base}.listener.exit"),
            name: None,
            target: target(),
            listener_type: SceneMachineListenerType::Exit,
            actions: exit_actions,
        });
    }
    if interaction_refs.contains_key("pressed") {
        listeners.push(SceneStateMachineListener {
            listener_id: format!("{base}.listener.down"),
            name: None,
            target: target(),
            listener_type: SceneMachineListenerType::Down,
            actions: vec![action("down", "pressed", true)],
        });
        listeners.push(SceneStateMachineListener {
            listener_id: format!("{base}.listener.up"),
            name: None,
            target: target(),
            listener_type: SceneMachineListenerType::Up,
            actions: vec![action("up", "pressed", false)],
        });
    }
    SceneStateMachine {
        node_id: base.clone(),
        name: Some(GENERATED_COMPONENT_PRESS_MACHINE_NAME.to_string()),
        instantiate_on_nested_occurrence: true,
        inputs: Vec::new(),
        listeners,
        layers: vec![SceneStateMachineLayer {
            node_id: format!("{base}.layer"),
            name: Some("Component Press".to_string()),
            states: vec![
                generated_state_base(format!("{base}.entry"), false),
                generated_any_state(format!("{base}.any")),
                generated_exit_state(format!("{base}.exit")),
            ],
            transitions: Vec::new(),
        }],
    }
}

fn append_generated_nested_dispatch_machines(
    source: &DocumentSource<'_>,
    scene_views: &[SceneView],
    lowering: &mut SceneAnimationLowering,
) {
    append_generated_nested_dispatch_machines_to(
        source,
        scene_views,
        &mut lowering.animation_trees,
        &mut lowering.diagnostics,
    );
}

pub(crate) fn append_generated_nested_dispatch_machines_to(
    source: &DocumentSource<'_>,
    scene_views: &[SceneView],
    animation_trees: &mut Vec<SceneAnimationTree>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) {
    let nested_interactive_artboards = animation_trees
        .iter()
        .filter_map(|tree| {
            let artboard_id = tree.artboard_id.as_ref()?;
            tree.state_machines
                .iter()
                .any(|machine| {
                    machine.instantiate_on_nested_occurrence
                        && machine.listeners.iter().any(|listener| {
                            matches!(
                                &listener.listener_type,
                                // Native text inputs take pointer focus through these
                                // listener groups, even without authored pointer actions.
                                SceneMachineListenerType::Keyboard
                                    | SceneMachineListenerType::TextInput
                                    | SceneMachineListenerType::Enter
                                    | SceneMachineListenerType::Exit
                                    | SceneMachineListenerType::Down
                                    | SceneMachineListenerType::Up
                                    | SceneMachineListenerType::Move
                                    | SceneMachineListenerType::Click
                                    | SceneMachineListenerType::DragStart
                                    | SceneMachineListenerType::DragEnd
                                    | SceneMachineListenerType::Drag
                            )
                        })
                })
                .then_some(artboard_id.clone())
        })
        .collect::<HashSet<_>>();
    if nested_interactive_artboards.is_empty() {
        return;
    }

    // Component instances form an artboard graph. Propagate pointer-interactive
    // content through that graph so a screen also gets a dispatch player when
    // the listener-bearing component is wrapped by one or more components.
    let mut interactive_artboards = nested_interactive_artboards;
    loop {
        let containing_artboards = scene_views
            .iter()
            .filter_map(|view| {
                let component_artboard_id = view.component_artboard_id.as_ref()?;
                interactive_artboards
                    .contains(component_artboard_id)
                    .then_some(view.artboard_id.clone())
            })
            .collect::<Vec<_>>();
        let mut changed = false;
        for artboard_id in containing_artboards {
            changed |= interactive_artboards.insert(artboard_id);
        }
        if !changed {
            break;
        }
    }

    let screen_artboards = source
        .rows
        .iter()
        .copied()
        .filter(|row| row_kind(*row) == ARTBOARD_KIND)
        .filter(|row| {
            row_data(*row)
                .and_then(|data| data.get("isComponent"))
                .and_then(Value::as_bool)
                != Some(true)
        })
        .map(|row| row.id)
        .collect::<HashSet<_>>();
    let mut screens_needing_dispatch = screen_artboards
        .into_iter()
        .filter(|artboard_id| interactive_artboards.contains(*artboard_id))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    screens_needing_dispatch.sort();
    screens_needing_dispatch.dedup();

    let mut occupied_ids = animation_trees
        .iter()
        .flat_map(animation_tree_semantic_ids)
        .collect::<HashSet<_>>();
    for artboard_id in screens_needing_dispatch {
        let existing_tree_index = animation_trees
            .iter()
            .position(|tree| tree.artboard_id.as_deref() == Some(artboard_id.as_str()));
        if existing_tree_index
            .is_some_and(|index| !animation_trees[index].state_machines.is_empty())
        {
            continue;
        }
        let mut machine = generated_nested_dispatch_machine(&artboard_id);
        if let Some(index) = existing_tree_index {
            compose_root_timeline_playback(&animation_trees[index], &mut machine);
        }
        let generated_ids = state_machine_semantic_ids(&machine).collect::<Vec<_>>();
        if let Some(collision) = generated_ids
            .iter()
            .find(|id| occupied_ids.contains(id.as_str()))
        {
            push_error(
                diagnostics,
                "animation.nested_dispatch.identity_collision",
                &artboard_id,
                format!("$.document.nodes[{artboard_id}].id"),
                format!(
                    "Generated nested-dispatch machine for interactive screen '{artboard_id}' collides with animation identity '{collision}'."
                ),
            );
            continue;
        }

        let tree_index = if let Some(index) = existing_tree_index {
            index
        } else {
            let tree_id = format!("{artboard_id}::animation_tree");
            if occupied_ids.contains(&tree_id) {
                push_error(
                    diagnostics,
                    "animation.nested_dispatch.identity_collision",
                    &artboard_id,
                    format!("$.document.nodes[{artboard_id}].id"),
                    format!(
                        "Generated nested dispatch cannot create animation tree '{tree_id}' because that identity is occupied."
                    ),
                );
                continue;
            }
            occupied_ids.insert(tree_id.clone());
            animation_trees.push(SceneAnimationTree {
                joysticks: Vec::new(),
                node_id: tree_id,
                artboard_id: Some(artboard_id.clone()),
                default_state_machine_id: None,
                linear_animations: Vec::new(),
                events: Vec::new(),
                state_machines: Vec::new(),
                rig_constraints: Vec::new(),
                data_binds: Vec::new(),
            });
            animation_trees.len() - 1
        };
        occupied_ids.extend(generated_ids);
        animation_trees[tree_index].state_machines.push(machine);
    }
}

fn generated_nested_dispatch_machine(artboard_id: &str) -> SceneStateMachine {
    let base = format!(
        "generated.nuxieNestedDispatch.{}",
        generated_id_part(artboard_id)
    );
    SceneStateMachine {
        node_id: base.clone(),
        name: Some(GENERATED_NESTED_DISPATCH_MACHINE_NAME.to_string()),
        instantiate_on_nested_occurrence: false,
        inputs: Vec::new(),
        listeners: Vec::new(),
        layers: vec![SceneStateMachineLayer {
            node_id: format!("{base}.layer"),
            name: Some("Nested Occurrence Dispatch".to_string()),
            states: vec![
                generated_state_base(format!("{base}.entry"), false),
                generated_any_state(format!("{base}.any")),
                generated_exit_state(format!("{base}.exit")),
            ],
            transitions: Vec::new(),
        }],
    }
}

const PRESSABLE_STATE_PROPS: [(&str, &str); 5] = [
    ("selectedStyle", "selected"),
    ("focusedStyle", "focused"),
    ("hoverStyle", "hover"),
    ("pressedStyle", "pressed"),
    ("disabledStyle", "disabled"),
];

const PRESSABLE_STYLE_FIELDS: [(&str, &str); 4] = [
    ("backgroundColor", PRESSABLE_STYLE_BACKGROUND_COLOR_PATH),
    ("borderColor", PRESSABLE_STYLE_BORDER_COLOR_PATH),
    ("color", PRESSABLE_STYLE_TEXT_COLOR_PATH),
    ("opacity", PRESSABLE_STYLE_OPACITY_PATH),
];

struct PressableVisualCandidate<'a> {
    node_id: String,
    artboard_id: String,
    design_artboard_id: String,
    source_owner_id: String,
    source_path: Vec<String>,
    props: Map<String, Value>,
    scene_view: Option<&'a SceneView>,
}

fn append_generated_pressable_visual_machines(
    source: &DocumentSource<'_>,
    scene_views: &[SceneView],
    lowering: &mut SceneAnimationLowering,
) {
    let rows_by_id = source
        .rows
        .iter()
        .copied()
        .map(|row| (row.id, row))
        .collect::<HashMap<_, _>>();
    let mut occupied_ids = lowering
        .animation_trees
        .iter()
        .flat_map(animation_tree_semantic_ids)
        .collect::<HashSet<_>>();
    let mut pressables = if scene_views.is_empty() {
        source
            .rows
            .iter()
            .copied()
            .filter(|row| !view_or_ancestor_hidden(row.id, &rows_by_id))
            .filter_map(|row| {
                Some(PressableVisualCandidate {
                    node_id: row.id.to_string(),
                    artboard_id: containing_artboard_id(row.id, &rows_by_id)?,
                    design_artboard_id: containing_artboard_id(row.id, &rows_by_id)?,
                    source_owner_id: row.id.to_string(),
                    source_path: vec!["data".to_string(), "view".to_string()],
                    props: pressable_props(row)?.clone(),
                    scene_view: None,
                })
            })
            .collect::<Vec<_>>()
    } else {
        scene_views
            .iter()
            .filter(|view| view.name == "Pressable")
            .filter_map(|view| {
                let (owner, source_path, authored_view) = pressable_source_view(view, &rows_by_id)?;
                if view_or_ancestor_hidden(owner.id, &rows_by_id)
                    || authored_view.get("hidden").and_then(Value::as_bool) == Some(true)
                {
                    return None;
                }
                Some(PressableVisualCandidate {
                    node_id: view.node_id.clone(),
                    artboard_id: view.artboard_id.clone(),
                    design_artboard_id: containing_artboard_id(owner.id, &rows_by_id)?,
                    source_owner_id: owner.id.to_string(),
                    source_path,
                    props: authored_view.get("props")?.as_object()?.clone(),
                    scene_view: Some(view),
                })
            })
            .collect::<Vec<_>>()
    };
    pressables.sort_by(|left, right| {
        left.artboard_id
            .cmp(&right.artboard_id)
            .then_with(|| left.node_id.cmp(&right.node_id))
    });

    for pressable in pressables {
        let node_id = pressable.node_id.as_str();
        let artboard_id = pressable.artboard_id;
        let props = &pressable.props;
        let design_tokens = pressable_design_tokens(source, &pressable.design_artboard_id);
        let mut state_styles = HashMap::<&str, Map<String, Value>>::new();
        let mut invalid = false;
        for (prop_name, state_name) in PRESSABLE_STATE_PROPS {
            let Some(value) = props.get(prop_name) else {
                continue;
            };
            let Some(style) = validated_pressable_state_style(
                node_id,
                prop_name,
                value,
                &design_tokens,
                &mut lowering.diagnostics,
            ) else {
                invalid = true;
                continue;
            };
            if !style.is_empty() {
                state_styles.insert(state_name, style);
            }
        }
        if invalid || state_styles.is_empty() {
            continue;
        }

        let pressable_view = pressable.scene_view;
        if !scene_views.is_empty() && pressable_view.is_none() {
            push_error(
                &mut lowering.diagnostics,
                "animation.pressable.unemitted_target",
                node_id,
                format!("$.document.nodes[{node_id}].data.view"),
                "Pressable visual styles require an emitted ordinary runtime view.",
            );
            continue;
        }
        let visual_node_id = pressable_view
            .map(|view| view.node_id.as_str())
            .unwrap_or(node_id);
        let uses_background = state_styles
            .values()
            .any(|style| style.contains_key(PRESSABLE_STYLE_BACKGROUND_COLOR_PATH));
        let uses_border = state_styles
            .values()
            .any(|style| style.contains_key(PRESSABLE_STYLE_BORDER_COLOR_PATH));
        let uses_text = state_styles
            .values()
            .any(|style| style.contains_key(PRESSABLE_STYLE_TEXT_COLOR_PATH));
        let uses_opacity = state_styles
            .values()
            .any(|style| style.contains_key(PRESSABLE_STYLE_OPACITY_PATH));

        if uses_background && pressable_view.is_some_and(|view| view.background_gradient.is_some())
        {
            push_error(
                &mut lowering.diagnostics,
                "animation.pressable.unsupported_gradient_background_state",
                node_id,
                format!("$.document.nodes[{node_id}].data.view.props"),
                "Pressable backgroundColor variants cannot target a gradient-backed fill.",
            );
            continue;
        }
        if uses_border && pressable_view.is_some_and(|view| view.border_color.is_none()) {
            push_error(
                &mut lowering.diagnostics,
                "animation.pressable.unemitted_border_target",
                node_id,
                format!("$.document.nodes[{node_id}].data.view.props"),
                "Pressable borderColor variants require an authored border width so a native stroke color target exists.",
            );
            continue;
        }

        let text_targets = if uses_text {
            pressable_text_targets(
                &artboard_id,
                scene_views,
                &pressable.source_owner_id,
                &pressable.source_path,
                &rows_by_id,
            )
        } else {
            Vec::new()
        };
        if uses_text && text_targets.is_empty() {
            push_error(
                &mut lowering.diagnostics,
                "animation.pressable.unemitted_text_target",
                node_id,
                format!("$.document.nodes[{node_id}].data.view.props"),
                "Pressable color variants require at least one emitted descendant Text paint target.",
            );
            continue;
        }

        let mut base_style = pressable_view.map_or_else(
            || pressable_state_style(props.get("style").unwrap_or(&Value::Null), &design_tokens),
            |view| {
                crate::pressable_base_style(
                    view.background_color,
                    None,
                    view.border_color,
                    view.opacity.or(Some(1.0)),
                )
            },
        );
        if uses_background {
            base_style
                .entry(PRESSABLE_STYLE_BACKGROUND_COLOR_PATH.to_string())
                .or_insert_with(|| Value::from(0_u32));
        }
        if uses_opacity {
            base_style
                .entry(PRESSABLE_STYLE_OPACITY_PATH.to_string())
                .or_insert_with(|| Value::from(1.0));
        }

        let selected = props
            .get("selected")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let disabled = props
            .get("disabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dynamic_states = if disabled {
            Vec::new()
        } else {
            ["focused", "hover", "pressed"]
                .into_iter()
                .filter(|state| state_styles.contains_key(state))
                .collect::<Vec<_>>()
        };
        let generated = generated_pressable_visual(PressableVisualParams {
            node_id: visual_node_id,
            pressable_id: props
                .get("pressableId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or(node_id),
            base_style: &base_style,
            state_styles: &state_styles,
            text_targets: &text_targets,
            dynamic_states: &dynamic_states,
            selected,
            disabled,
            uses_background,
            uses_border,
            uses_text,
            uses_opacity,
        });
        let generated_ids = generated
            .animations
            .iter()
            .map(|animation| animation.node_id.clone())
            .chain(state_machine_semantic_ids(&generated.machine))
            .collect::<Vec<_>>();
        if let Some(collision) = generated_ids
            .iter()
            .find(|id| occupied_ids.contains(id.as_str()))
        {
            push_error(
                &mut lowering.diagnostics,
                "animation.schema.duplicate_id",
                node_id,
                format!("$.document.nodes[{node_id}].id"),
                format!(
                    "Generated Pressable visual machine collides with animation identity '{collision}'."
                ),
            );
            continue;
        }

        let tree_index = if let Some(index) = lowering
            .animation_trees
            .iter()
            .position(|tree| tree.artboard_id.as_deref() == Some(artboard_id.as_str()))
        {
            index
        } else {
            let tree_id = format!("{artboard_id}::animation_tree");
            if occupied_ids.contains(&tree_id) {
                push_error(
                    &mut lowering.diagnostics,
                    "animation.schema.duplicate_id",
                    node_id,
                    format!("$.document.nodes[{node_id}].id"),
                    format!(
                        "Generated Pressable visual cannot create animation tree '{tree_id}' because that identity is occupied."
                    ),
                );
                continue;
            }
            occupied_ids.insert(tree_id.clone());
            lowering.animation_trees.push(SceneAnimationTree {
                joysticks: Vec::new(),
                node_id: tree_id,
                artboard_id: Some(artboard_id.clone()),
                default_state_machine_id: None,
                linear_animations: Vec::new(),
                events: Vec::new(),
                state_machines: Vec::new(),
                rig_constraints: Vec::new(),
                data_binds: Vec::new(),
            });
            lowering.animation_trees.len() - 1
        };
        occupied_ids.extend(generated_ids);
        let layer = &generated.machine.layers[0];
        for animation in &generated.animations {
            for track in &animation.tracks {
                for property in &track.properties {
                    lowering.generated_property_owners.push(SceneGeneratedPropertyOwner {
                        artboard_id: artboard_id.clone(),
                        authored_host_node_id: pressable.source_owner_id.clone(),
                        target: track.target.clone(),
                        property: property.property,
                        animation_id: animation.node_id.clone(),
                        machine_id: generated.machine.node_id.clone(),
                        layer_id: layer.node_id.clone(),
                        layer_order: 0,
                    });
                }
            }
        }
        let tree = &mut lowering.animation_trees[tree_index];
        tree.linear_animations.extend(generated.animations);
        tree.state_machines.push(generated.machine);
    }
}

struct PressableVisualParams<'a> {
    node_id: &'a str,
    pressable_id: &'a str,
    base_style: &'a Map<String, Value>,
    state_styles: &'a HashMap<&'a str, Map<String, Value>>,
    text_targets: &'a [(String, u32)],
    dynamic_states: &'a [&'a str],
    selected: bool,
    disabled: bool,
    uses_background: bool,
    uses_border: bool,
    uses_text: bool,
    uses_opacity: bool,
}

struct GeneratedPressableVisual {
    animations: Vec<SceneLinearAnimation>,
    machine: SceneStateMachine,
}

/// Implementation-private semantic address shared by the generated visual
/// lowerer and the Rust app layer that owns live focus. Browser/React callers
/// never receive this identity.
pub fn generated_pressable_visual_machine_id(node_id: &str) -> String {
    format!("generated.nuxiePressable.{}", generated_id_part(node_id))
}

/// Stable per-artboard semantic identity for publication-owned Pressable
/// listener actions.
///
/// This machine is deliberately distinct from the optional visual-state
/// machine: all Pressables advanced by one named player share this interaction
/// machine, including Pressables without hover, pressed, or focus styling.
pub fn generated_pressable_interaction_machine_id(artboard_id: &str) -> String {
    format!(
        "generated.nuxiePressableInteraction.{}",
        generated_id_part(artboard_id)
    )
}

/// Stable semantic identity for one Pressable release listener in the shared
/// publication-owned interaction machine for an artboard.
pub fn generated_pressable_interaction_release_listener_id(
    artboard_id: &str,
    node_id: &str,
) -> String {
    format!(
        "{}.listener.release.{}",
        generated_pressable_interaction_machine_id(artboard_id),
        generated_id_part(node_id)
    )
}

pub fn generated_pressable_visual_focus_input_id(node_id: &str) -> String {
    generated_pressable_visual_input_id(node_id, "focused")
}

pub fn generated_pressable_visual_hover_input_id(node_id: &str) -> String {
    generated_pressable_visual_input_id(node_id, "hover")
}

pub fn generated_pressable_visual_pressed_input_id(node_id: &str) -> String {
    generated_pressable_visual_input_id(node_id, "pressed")
}

fn generated_pressable_visual_input_id(node_id: &str, state: &str) -> String {
    format!(
        "{}.input.{state}",
        generated_pressable_visual_machine_id(node_id)
    )
}

fn generated_pressable_visual(params: PressableVisualParams<'_>) -> GeneratedPressableVisual {
    let base = generated_pressable_visual_machine_id(params.node_id);
    let input_ids = params
        .dynamic_states
        .iter()
        .map(|state| (*state, format!("{base}.input.{state}")))
        .collect::<HashMap<_, _>>();
    let inputs = params
        .dynamic_states
        .iter()
        .map(|state| SceneStateMachineInput::Boolean {
            input_id: input_ids[*state].clone(),
            name: format!(
                "{} {}",
                params.pressable_id,
                match *state {
                    "hover" => "hovered",
                    "pressed" => "pressed",
                    "focused" => "focused",
                    state => state,
                }
            ),
            default_value: false,
        })
        .collect::<Vec<_>>();
    let listeners =
        generated_pressable_listeners(&base, params.node_id, &input_ids, params.disabled);

    let combination_count = 1_usize << params.dynamic_states.len();
    let mut animations = Vec::with_capacity(combination_count);
    let mut states = vec![
        generated_state_base(format!("{base}.entry"), false),
        generated_any_state(format!("{base}.any")),
        generated_exit_state(format!("{base}.exit")),
    ];
    let mut state_ids = Vec::with_capacity(combination_count);
    for combination in 0..combination_count {
        let active_states = params
            .dynamic_states
            .iter()
            .enumerate()
            .filter_map(|(index, state)| ((combination & (1 << index)) != 0).then_some(*state))
            .collect::<Vec<_>>();
        let suffix = if active_states.is_empty() {
            "base".to_string()
        } else {
            active_states.join("_")
        };
        let animation_id = format!("{base}.animation.{suffix}");
        let state_id = format!("{base}.state.{suffix}");
        let style = effective_pressable_style(
            params.base_style,
            params.state_styles,
            params.selected,
            &active_states,
            params.disabled,
        );
        animations.push(pressable_style_animation(
            &animation_id,
            format!("{} {}", params.pressable_id, suffix.replace('_', " ")),
            params.node_id,
            &style,
            params.text_targets,
            params.uses_background,
            params.uses_border,
            params.uses_text,
            params.uses_opacity,
        ));
        states.push(SceneLayerState::Animation {
            base: generated_base(state_id.clone(), true),
            animation_id,
            speed: 1.0,
        });
        state_ids.push(state_id);
    }

    let mut transitions = vec![pressable_transition(
        format!("{base}.transition.entry"),
        format!("{base}.entry"),
        state_ids[0].clone(),
        Vec::new(),
    )];
    for from in 0..combination_count {
        for to in 0..combination_count {
            if from == to {
                continue;
            }
            let conditions = params
                .dynamic_states
                .iter()
                .enumerate()
                .map(
                    |(index, state)| SceneStateTransitionCondition::BooleanEquals {
                        input_id: input_ids[*state].clone(),
                        value: (to & (1 << index)) != 0,
                    },
                )
                .collect();
            transitions.push(pressable_transition(
                format!("{base}.transition.{from}.{to}"),
                state_ids[from].clone(),
                state_ids[to].clone(),
                conditions,
            ));
        }
    }

    GeneratedPressableVisual {
        animations,
        machine: SceneStateMachine {
            node_id: base.clone(),
            name: Some("Generated Nuxie Pressable Visual".to_string()),
            instantiate_on_nested_occurrence: true,
            inputs,
            listeners,
            layers: vec![SceneStateMachineLayer {
                node_id: format!("{base}.layer"),
                name: Some(format!("{} visual state", params.pressable_id)),
                states,
                transitions,
            }],
        },
    }
}

fn generated_pressable_listeners(
    base: &str,
    node_id: &str,
    input_ids: &HashMap<&str, String>,
    disabled: bool,
) -> Vec<SceneStateMachineListener> {
    if disabled {
        return Vec::new();
    }
    let target = || SceneAnimationTarget::View {
        node_id: node_id.to_string(),
        role: SceneAnimationTargetRole::Shape,
    };
    let mut listeners = Vec::new();
    if let Some(input_id) = input_ids.get("hover") {
        listeners.push(SceneStateMachineListener {
            listener_id: format!("{base}.listener.enter"),
            name: None,
            target: target(),
            listener_type: SceneMachineListenerType::Enter,
            actions: vec![pressable_boolean_action(
                format!("{base}.listener.enter.hover"),
                input_id.clone(),
                true,
            )],
        });
    }
    let mut exit_actions = Vec::new();
    if let Some(input_id) = input_ids.get("hover") {
        exit_actions.push(pressable_boolean_action(
            format!("{base}.listener.exit.hover"),
            input_id.clone(),
            false,
        ));
    }
    if let Some(input_id) = input_ids.get("pressed") {
        exit_actions.push(pressable_boolean_action(
            format!("{base}.listener.exit.pressed"),
            input_id.clone(),
            false,
        ));
    }
    if !exit_actions.is_empty() {
        listeners.push(SceneStateMachineListener {
            listener_id: format!("{base}.listener.exit"),
            name: None,
            target: target(),
            listener_type: SceneMachineListenerType::Exit,
            actions: exit_actions,
        });
    }
    if let Some(input_id) = input_ids.get("pressed") {
        listeners.push(SceneStateMachineListener {
            listener_id: format!("{base}.listener.down"),
            name: None,
            target: target(),
            listener_type: SceneMachineListenerType::Down,
            actions: vec![pressable_boolean_action(
                format!("{base}.listener.down.pressed"),
                input_id.clone(),
                true,
            )],
        });
        listeners.push(SceneStateMachineListener {
            listener_id: format!("{base}.listener.up"),
            name: None,
            target: target(),
            listener_type: SceneMachineListenerType::Up,
            actions: vec![pressable_boolean_action(
                format!("{base}.listener.up.pressed"),
                input_id.clone(),
                false,
            )],
        });
    }
    listeners
}

fn pressable_boolean_action(
    action_id: String,
    input_id: String,
    value: bool,
) -> SceneMachineListenerAction {
    SceneMachineListenerAction::Boolean {
        action_id,
        input_id,
        value: SceneListenerBooleanValue::Set(value),
    }
}

fn pressable_transition(
    node_id: String,
    from_state_id: String,
    to_state_id: String,
    conditions: Vec<SceneStateTransitionCondition>,
) -> SceneStateTransition {
    SceneStateTransition {
        node_id,
        from_state_id,
        to_state_id,
        conditions,
        fire_actions: Vec::new(),
        mix: 0.0,
        mix_time_mode: SceneTransitionTimeMode::Milliseconds,
        exit_time: None,
        exit_time_mode: SceneTransitionTimeMode::Milliseconds,
        random_weight: 1.0,
        enable_exit_time: false,
        pause_on_exit: false,
        enable_early_exit: true,
        hold: false,
    }
}

fn effective_pressable_style(
    base: &Map<String, Value>,
    state_styles: &HashMap<&str, Map<String, Value>>,
    selected: bool,
    active_states: &[&str],
    disabled: bool,
) -> Map<String, Value> {
    let mut style = base.clone();
    if selected {
        merge_pressable_overlay(&mut style, state_styles.get("selected"));
    }
    for state in ["focused", "hover", "pressed"] {
        if active_states.contains(&state) {
            merge_pressable_overlay(&mut style, state_styles.get(state));
        }
    }
    if disabled {
        merge_pressable_overlay(&mut style, state_styles.get("disabled"));
    }
    style
}

fn merge_pressable_overlay(output: &mut Map<String, Value>, overlay: Option<&Map<String, Value>>) {
    if let Some(overlay) = overlay {
        output.extend(overlay.clone());
    }
}

#[allow(clippy::too_many_arguments)]
fn pressable_style_animation(
    animation_id: &str,
    name: String,
    node_id: &str,
    style: &Map<String, Value>,
    text_targets: &[(String, u32)],
    uses_background: bool,
    uses_border: bool,
    uses_text: bool,
    uses_opacity: bool,
) -> SceneLinearAnimation {
    let mut tracks = Vec::new();
    if uses_background {
        tracks.push(pressable_style_track(
            animation_id,
            node_id,
            SceneAnimationTargetRole::FillColor,
            SceneAnimationProperty::Color,
            SceneAnimationValueType::Color,
            style[PRESSABLE_STYLE_BACKGROUND_COLOR_PATH].clone(),
        ));
    }
    if uses_border {
        tracks.push(pressable_style_track(
            animation_id,
            node_id,
            SceneAnimationTargetRole::StrokeColor,
            SceneAnimationProperty::Color,
            SceneAnimationValueType::Color,
            style[PRESSABLE_STYLE_BORDER_COLOR_PATH].clone(),
        ));
    }
    if uses_opacity {
        tracks.push(pressable_style_track(
            animation_id,
            node_id,
            SceneAnimationTargetRole::Shape,
            SceneAnimationProperty::Opacity,
            SceneAnimationValueType::Number,
            style[PRESSABLE_STYLE_OPACITY_PATH].clone(),
        ));
    }
    if uses_text {
        for (text_node_id, base_color) in text_targets {
            tracks.push(pressable_style_track(
                animation_id,
                text_node_id,
                SceneAnimationTargetRole::TextFillColor,
                SceneAnimationProperty::Color,
                SceneAnimationValueType::Color,
                style
                    .get(PRESSABLE_STYLE_TEXT_COLOR_PATH)
                    .cloned()
                    .unwrap_or_else(|| Value::from(*base_color)),
            ));
        }
    }
    SceneLinearAnimation {
        node_id: animation_id.to_string(),
        name: Some(name),
        fps: 60.0,
        duration: 1.0,
        speed: 1.0,
        loop_value: 0,
        enable_work_area: None,
        work_start: None,
        work_end: None,
        quantize: None,
        tracks,
    }
}

fn pressable_style_track(
    animation_id: &str,
    node_id: &str,
    role: SceneAnimationTargetRole,
    property: SceneAnimationProperty,
    value_type: SceneAnimationValueType,
    value: Value,
) -> SceneAnimationTrack {
    let suffix = match role {
        SceneAnimationTargetRole::Gradient
        | SceneAnimationTargetRole::GradientStop(_)
        | SceneAnimationTargetRole::BoxGradient => "background",
        SceneAnimationTargetRole::Video => "video",
        SceneAnimationTargetRole::Shape | SceneAnimationTargetRole::ScreenOpacity => "opacity",
        SceneAnimationTargetRole::FillColor => "background",
        SceneAnimationTargetRole::TextFillColor => "text",
        SceneAnimationTargetRole::StrokeColor => "border",
        SceneAnimationTargetRole::LayoutStyle | SceneAnimationTargetRole::Layout | SceneAnimationTargetRole::Rectangle | SceneAnimationTargetRole::Stroke
        | SceneAnimationTargetRole::TextInput | SceneAnimationTargetRole::Text | SceneAnimationTargetRole::TextStyle(_) | SceneAnimationTargetRole::TextRun(_)
        | SceneAnimationTargetRole::Script | SceneAnimationTargetRole::CustomProperty
        | SceneAnimationTargetRole::LiveFlight(_)
        | SceneAnimationTargetRole::TextModifier(_) | SceneAnimationTargetRole::TextModifierRange(..)
        | SceneAnimationTargetRole::Bone(_) | SceneAnimationTargetRole::RigTarget
        | SceneAnimationTargetRole::RigPath => "style",
    };
    let target_id = generated_id_part(node_id);
    SceneAnimationTrack {
        generated: true,
        node_id: format!("{animation_id}.track.{target_id}.{suffix}"),
        target: SceneAnimationTarget::View {
            node_id: node_id.to_string(),
            role,
        },
        properties: vec![SceneAnimationPropertyTrack {
            node_id: format!("{animation_id}.property.{target_id}.{suffix}"),
            property,
            value_type,
            mix_behavior: SceneAnimationMixBehavior::Interpolate,
            script_input: None,
            key_frames: vec![SceneAnimationKeyFrame {
                node_id: format!("{animation_id}.key.{target_id}.{suffix}"),
                frame: 0.0,
                value_type,
                value,
                interpolation: Some(serde_json::json!({ "type": "linear" })),
                theme: None,
            }],
        }],
    }
}

fn validated_pressable_state_style(
    node_id: &str,
    prop_name: &str,
    value: &Value,
    design_tokens: &Map<String, Value>,
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
) -> Option<Map<String, Value>> {
    let mut authored = Map::new();
    flatten_style_value(value, &mut authored);
    if authored.is_empty()
        && !value.is_null()
        && value != &Value::Bool(false)
        && !matches!(value, Value::Array(items) if items.is_empty())
        && !matches!(value, Value::Object(object) if object.is_empty())
    {
        push_error(
            diagnostics,
            "animation.pressable.invalid_state_style",
            node_id,
            format!("$.document.nodes[{node_id}].data.view.props.{prop_name}"),
            format!("Pressable {prop_name} must be a style object or style array."),
        );
        return None;
    }
    let parsed = pressable_state_style(value, design_tokens);
    let mut valid = true;
    for key in authored.keys() {
        let Some((_, path)) = PRESSABLE_STYLE_FIELDS
            .iter()
            .find(|(field, _)| field == &key.as_str())
        else {
            push_error(
                diagnostics,
                "animation.pressable.unsupported_state_style_field",
                node_id,
                format!("$.document.nodes[{node_id}].data.view.props.{prop_name}.{key}"),
                format!(
                    "Pressable {prop_name}.{key} is reachable but has no native Rive style target."
                ),
            );
            valid = false;
            continue;
        };
        if !parsed.contains_key(*path) {
            push_error(
                diagnostics,
                "animation.pressable.invalid_state_style_value",
                node_id,
                format!("$.document.nodes[{node_id}].data.view.props.{prop_name}.{key}"),
                format!(
                    "Pressable {prop_name}.{key} could not be resolved to a native Rive value."
                ),
            );
            valid = false;
        }
    }
    valid.then_some(parsed)
}

fn pressable_props(row: DocumentRow<'_>) -> Option<&Map<String, Value>> {
    let view = row_data(row)?.get("view")?.as_object()?;
    (view.get("systemId").and_then(Value::as_str) == Some("Pressable"))
        .then(|| view.get("props").and_then(Value::as_object))
        .flatten()
}

fn pressable_source_view<'a>(
    scene_view: &SceneView,
    rows_by_id: &HashMap<&str, DocumentRow<'a>>,
) -> Option<(DocumentRow<'a>, Vec<String>, &'a Map<String, Value>)> {
    if let Some(source) = scene_view.embedded_source.as_ref() {
        let owner = rows_by_id.get(source.owner_node_id.as_str()).copied()?;
        let mut current = owner.data;
        for segment in source.path.iter().map(String::as_str) {
            if segment == "data" && std::ptr::eq(current, owner.data) {
                continue;
            }
            current = if let Some(object) = current.as_object() {
                object.get(segment)?
            } else {
                current.as_array()?.get(segment.parse::<usize>().ok()?)?
            };
        }
        let authored_view = current.as_object()?;
        return (authored_view.get("systemId").and_then(Value::as_str) == Some("Pressable"))
            .then_some((owner, source.path.clone(), authored_view));
    }

    let source_id = scene_view
        .view_node_id
        .as_deref()
        .unwrap_or(scene_view.node_id.as_str());
    let owner = rows_by_id.get(source_id).copied()?;
    let authored_view = row_data(owner)?.get("view")?.as_object()?;
    (authored_view.get("systemId").and_then(Value::as_str) == Some("Pressable")).then_some((
        owner,
        vec!["data".to_string(), "view".to_string()],
        authored_view,
    ))
}

fn pressable_text_targets(
    artboard_id: &str,
    scene_views: &[SceneView],
    pressable_owner_id: &str,
    pressable_source_path: &[String],
    rows_by_id: &HashMap<&str, DocumentRow<'_>>,
) -> Vec<(String, u32)> {
    let mut targets = scene_views
        .iter()
        .filter(|view| view.artboard_id == artboard_id)
        .filter(|view| view.component_type.as_deref() == Some("Text"))
        .filter(|view| {
            scene_view_source_address(view, rows_by_id).is_some_and(|(owner_id, path)| {
                (owner_id == pressable_owner_id
                    && path.len() > pressable_source_path.len()
                    && path.starts_with(pressable_source_path))
                    || view_descends_from(&owner_id, pressable_owner_id, rows_by_id)
            })
        })
        .map(|view| {
            (
                view.node_id.clone(),
                view.text_runs
                    .first()
                    .and_then(|run| run.color)
                    .or(view.text_color)
                    .unwrap_or(0xff11_1827),
            )
        })
        .collect::<Vec<_>>();
    targets.sort_by(|left, right| left.0.cmp(&right.0));
    targets
}

fn scene_view_source_address(
    scene_view: &SceneView,
    rows_by_id: &HashMap<&str, DocumentRow<'_>>,
) -> Option<(String, Vec<String>)> {
    if let Some(source) = scene_view.embedded_source.as_ref() {
        let owner = rows_by_id.get(source.owner_node_id.as_str())?;
        return Some((owner.id.to_string(), source.path.clone()));
    }
    let source_id = scene_view
        .view_node_id
        .as_deref()
        .unwrap_or(scene_view.node_id.as_str());
    let owner = rows_by_id.get(source_id)?;
    Some((owner.id.to_string(), Vec::new()))
}

fn view_descends_from(
    node_id: &str,
    ancestor_id: &str,
    rows_by_id: &HashMap<&str, DocumentRow<'_>>,
) -> bool {
    let mut current = rows_by_id.get(node_id).and_then(|row| row.parent_id);
    let mut visited = HashSet::new();
    while let Some(id) = current {
        if id == ancestor_id {
            return true;
        }
        if !visited.insert(id) {
            return false;
        }
        current = rows_by_id.get(id).and_then(|row| row.parent_id);
    }
    false
}

fn pressable_design_tokens(source: &DocumentSource<'_>, artboard_id: &str) -> Map<String, Value> {
    let binding =
        crate::design_tokens::binding_for(source.design_system.screen_design_systems, artboard_id);
    let systems = crate::design_tokens::tokens_by_id(source.design_system.design_systems);
    let default = source
        .project_data
        .and_then(|data| data.get("designSystem"))
        .and_then(|design| design.get("defaultDesignSystemId"))
        .and_then(Value::as_str);
    crate::design_tokens::resolve(binding, &systems, default).values
}

/// Lowers the canonical ProjectDO interaction family. A view press is authored
/// under `view -> interaction_tree -> interaction -> interaction_action`; the
/// journey graph consumes the resulting semantic event but does not own the
/// physical gesture. Keeping that distinction here makes retained scenes and
/// cold publication observe the same document-shaped source of truth.
fn append_generated_project_interactions(
    source: &DocumentSource<'_>,
    lowering: &mut SceneAnimationLowering,
) {
    let rows_by_id = source
        .rows
        .iter()
        .copied()
        .map(|row| (row.id, row))
        .collect::<HashMap<_, _>>();
    let mut children_by_parent_id = HashMap::<&str, Vec<DocumentRow<'_>>>::new();
    for row in source.rows.iter().copied() {
        if let Some(parent_id) = row.parent_id {
            children_by_parent_id
                .entry(parent_id)
                .or_default()
                .push(row);
        }
    }
    for children in children_by_parent_id.values_mut() {
        children.sort_by(compare_rows);
    }
    let animation_artboard_by_id = lowering
        .animation_trees
        .iter()
        .filter_map(|tree| {
            tree.artboard_id
                .as_deref()
                .map(|artboard_id| (tree, artboard_id))
        })
        .flat_map(|(tree, artboard_id)| {
            tree.linear_animations
                .iter()
                .map(move |animation| (animation.node_id.clone(), artboard_id.to_string()))
        })
        .collect::<HashMap<_, _>>();
    let mut occupied_ids = lowering
        .animation_trees
        .iter()
        .flat_map(animation_tree_semantic_ids)
        .collect::<HashSet<_>>();
    let mut emitted_host_triggers = HashSet::new();

    let mut interaction_trees = source
        .rows
        .iter()
        .copied()
        .filter(|row| row_kind(*row) == INTERACTION_TREE_KIND)
        .collect::<Vec<_>>();
    interaction_trees.sort_by(compare_rows);

    for interaction_tree in interaction_trees {
        let Some(host_node) = interaction_tree
            .parent_id
            .and_then(|parent_id| rows_by_id.get(parent_id).copied())
        else {
            continue;
        };
        let host_kind = row_kind(host_node);
        if !matches!(host_kind, ARTBOARD_KIND | VIEW_KIND)
            || view_or_ancestor_hidden(host_node.id, &rows_by_id)
            || view_disabled(host_node)
        {
            continue;
        }
        let Some(host_artboard_id) = containing_artboard_id(host_node.id, &rows_by_id) else {
            continue;
        };

        for interaction in children_of_kind(
            &children_by_parent_id,
            interaction_tree.id,
            INTERACTION_KIND,
        ) {
            let interaction_data = row_data(interaction);
            if interaction_data
                .and_then(|data| data.get("enabled"))
                .and_then(Value::as_bool)
                == Some(false)
            {
                continue;
            }
            let Some(trigger) = interaction_data
                .and_then(|data| data.get("trigger"))
                .and_then(Value::as_object)
            else {
                continue;
            };
            let Some(trigger_name) = trigger
                .get("type")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            if trigger_name == "long_press" {
                let duration = trigger
                    .get("minMs")
                    .filter(|value| !value.is_null())
                    .map(|value| format!("{value} ms"))
                    .unwrap_or_else(|| "a minimum hold duration".to_string());
                push_warning(
                    &mut lowering.diagnostics,
                    "animation.interaction.unsupported_long_press_duration",
                    interaction.id,
                    format!("$.document.nodes[{}].data.trigger", interaction.id),
                    format!(
                        "long_press requires {duration}, but typed Rive listeners expose no timer or duration primitive; the interaction was not approximated as press."
                    ),
                );
                continue;
            }
            if trigger_name == "drag"
                && ["direction", "threshold"]
                    .iter()
                    .any(|field| trigger.get(*field).is_some_and(|value| !value.is_null()))
            {
                push_warning(
                    &mut lowering.diagnostics,
                    "animation.interaction.unsupported_drag_constraint",
                    interaction.id,
                    format!("$.document.nodes[{}].data.trigger", interaction.id),
                    "Constrained drag interactions cannot lower natively because typed Rive drag listeners do not encode ProjectDO direction or threshold semantics.",
                );
                continue;
            }
            let actions = children_of_kind(
                &children_by_parent_id,
                interaction.id,
                INTERACTION_ACTION_KIND,
            );
            if actions.is_empty() {
                continue;
            }

            if actions.len() == 1 {
                if let Some(action) = start_animation_action(actions[0]) {
                    append_project_interaction_start_animation(
                        lowering,
                        &mut occupied_ids,
                        &animation_artboard_by_id,
                        &rows_by_id,
                        host_node,
                        &host_artboard_id,
                        interaction,
                        actions[0],
                        action,
                        trigger_name,
                    );
                    continue;
                }
            }
            for action in actions
                .iter()
                .copied()
                .filter(|action| start_animation_action(*action).is_some())
            {
                push_warning(
                    &mut lowering.diagnostics,
                    "animation.interaction.unsupported_start_animation_chain",
                    action.id,
                    format!("$.document.nodes[{}].data.action", action.id),
                    "start_animation only lowers natively when it is the sole immediate action on the interaction.",
                );
            }

            let Some(listener_type) = pointer_listener_type(trigger_name) else {
                push_warning(
                    &mut lowering.diagnostics,
                    "animation.interaction.unsupported_host_trigger",
                    interaction.id,
                    format!("$.document.nodes[{}].data.trigger", interaction.id),
                    "Host runtime interactions only lower natively for simple press, press_in, press_out, hover, and unconstrained drag gestures.",
                );
                continue;
            };
            let target_node_ids = match host_kind {
                VIEW_KIND => vec![host_node.id.to_string()],
                ARTBOARD_KIND if trigger_name == "press" => source
                    .rows
                    .iter()
                    .copied()
                    .filter(|row| row_kind(*row) == VIEW_KIND)
                    .filter(|row| is_enabled_pressable(*row))
                    .filter(|row| !view_or_ancestor_hidden(row.id, &rows_by_id))
                    .filter(|row| {
                        containing_artboard_id(row.id, &rows_by_id).as_deref()
                            == Some(host_artboard_id.as_str())
                    })
                    .map(|row| row.id.to_string())
                    .collect(),
                _ => Vec::new(),
            };
            if target_node_ids.is_empty() {
                if host_kind != ARTBOARD_KIND {
                    push_warning(
                        &mut lowering.diagnostics,
                        "animation.interaction.unemitted_host_target",
                        interaction.id,
                        format!("$.document.nodes[{}].data.trigger", interaction.id),
                        "Host runtime interaction skipped because its host exposes no enabled semantic hit target.",
                    );
                }
                continue;
            }
            for target_node_id in target_node_ids {
                let target_node = rows_by_id
                    .get(target_node_id.as_str())
                    .copied()
                    .expect("interaction targets come from the document index");
                let action_id = control_action_id(target_node);
                if !emitted_host_triggers.insert(format!(
                    "{target_node_id}\0{trigger_name}\0{}",
                    action_id.unwrap_or_default()
                )) {
                    continue;
                }
                let emitted = append_generated_host_event(
                    lowering,
                    &mut occupied_ids,
                    &host_artboard_id,
                    rows_by_id
                        .get(host_artboard_id.as_str())
                        .copied()
                        .and_then(row_data)
                        .and_then(|data| data.get("isComponent"))
                        .and_then(Value::as_bool)
                        == Some(true),
                    &target_node_id,
                    trigger_name,
                    action_id,
                    listener_type.clone(),
                    view_or_ancestor_instance_id(target_node.id, &rows_by_id).as_deref(),
                    interaction.id,
                );
                if emitted && trigger_name == "press" {
                    append_authored_press_target(
                        lowering,
                        &host_artboard_id,
                        host_node.id,
                        &target_node_id,
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn append_project_interaction_start_animation(
    lowering: &mut SceneAnimationLowering,
    occupied_ids: &mut HashSet<String>,
    animation_artboard_by_id: &HashMap<String, String>,
    rows_by_id: &HashMap<&str, DocumentRow<'_>>,
    host_node: DocumentRow<'_>,
    host_artboard_id: &str,
    interaction: DocumentRow<'_>,
    action_node: DocumentRow<'_>,
    action: &Map<String, Value>,
    trigger_name: &str,
) {
    let host_kind = row_kind(host_node);
    let Some(trigger) = start_animation_trigger(trigger_name, host_kind) else {
        push_warning(
            &mut lowering.diagnostics,
            "animation.interaction.unsupported_start_animation_trigger",
            action_node.id,
            format!("$.document.nodes[{}].data.action", action_node.id),
            "start_animation only lowers natively for simple press, press_in, press_out, hover, and artboard start interactions.",
        );
        return;
    };
    let pointer_target_node_ids = match &trigger {
        GeneratedTrigger::Pointer(_) if host_kind == VIEW_KIND => vec![host_node.id.to_string()],
        GeneratedTrigger::Pointer(_) => {
            let mut targets = rows_by_id
                .values()
                .copied()
                .filter(|row| row_kind(*row) == VIEW_KIND)
                .filter(|row| is_enabled_pressable(*row))
                .filter(|row| !view_or_ancestor_hidden(row.id, rows_by_id))
                .filter(|row| {
                    containing_artboard_id(row.id, rows_by_id).as_deref() == Some(host_artboard_id)
                })
                .collect::<Vec<_>>();
            targets.sort_by(compare_rows);
            targets.into_iter().map(|row| row.id.to_string()).collect()
        }
        GeneratedTrigger::ArtboardStart => Vec::new(),
    };
    if matches!(&trigger, GeneratedTrigger::Pointer(_)) && pointer_target_node_ids.is_empty() {
        if host_kind != ARTBOARD_KIND {
            push_warning(
                &mut lowering.diagnostics,
                "animation.interaction.unemitted_host_target",
                interaction.id,
                format!("$.document.nodes[{}].data.trigger", interaction.id),
                "start_animation skipped because the interaction host exposes no enabled semantic hit target.",
            );
        }
        return;
    }
    let Some(animation_id) = action
        .get("animationId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        push_warning(
            &mut lowering.diagnostics,
            "animation.interaction.invalid_start_animation",
            action_node.id,
            format!(
                "$.document.nodes[{}].data.action.animationId",
                action_node.id
            ),
            "start_animation action is missing animationId.",
        );
        return;
    };
    let Some(animation_artboard_id) = animation_artboard_by_id.get(animation_id) else {
        push_warning(
            &mut lowering.diagnostics,
            "animation.interaction.unresolved_animation",
            action_node.id,
            format!(
                "$.document.nodes[{}].data.action.animationId",
                action_node.id
            ),
            format!("start_animation action references unknown animation '{animation_id}'."),
        );
        return;
    };
    if animation_artboard_id != host_artboard_id {
        push_warning(
            &mut lowering.diagnostics,
            "animation.interaction.cross_artboard_animation",
            action_node.id,
            format!(
                "$.document.nodes[{}].data.action.animationId",
                action_node.id
            ),
            format!(
                "start_animation action references animation '{animation_id}' outside host artboard '{host_artboard_id}'."
            ),
        );
        return;
    }

    let authored_press_target_ids = (trigger_name == "press")
        .then(|| pointer_target_node_ids.clone())
        .unwrap_or_default();
    let machine = generated_start_animation_machine(GeneratedMachineParams {
        handler_id: interaction.id,
        action_id: action_node.id,
        animation_id,
        pointer_target_node_ids,
        trigger,
        reverse: action.get("direction").and_then(Value::as_str) == Some("reverse"),
        restart: action
            .get("restart")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    });
    let generated_ids = state_machine_semantic_ids(&machine).collect::<Vec<_>>();
    if let Some(collision) = generated_ids
        .iter()
        .find(|id| occupied_ids.contains(id.as_str()))
    {
        push_warning(
            &mut lowering.diagnostics,
            "animation.schema.duplicate_id",
            action_node.id,
            format!("$.document.nodes[{}].id", action_node.id),
            format!(
                "Generated start-animation machine collides with animation identity '{collision}'."
            ),
        );
        return;
    }
    let Some(tree) = lowering.animation_trees.iter_mut().find(|tree| {
        tree.artboard_id.as_deref() == Some(animation_artboard_id.as_str())
            && tree
                .linear_animations
                .iter()
                .any(|animation| animation.node_id == animation_id)
    }) else {
        return;
    };
    occupied_ids.extend(generated_ids);
    tree.state_machines.push(machine);
    append_authored_press_targets(
        lowering,
        host_artboard_id,
        host_node.id,
        &authored_press_target_ids,
    );
}

fn append_authored_press_targets(
    lowering: &mut SceneAnimationLowering,
    artboard_id: &str,
    authored_host_node_id: &str,
    target_node_ids: &[String],
) {
    for target_node_id in target_node_ids {
        append_authored_press_target(lowering, artboard_id, authored_host_node_id, target_node_id);
    }
}

fn append_authored_press_target(
    lowering: &mut SceneAnimationLowering,
    artboard_id: &str,
    authored_host_node_id: &str,
    target_node_id: &str,
) {
    let target = SceneAuthoredPressTarget {
        artboard_id: artboard_id.to_string(),
        target_node_id: target_node_id.to_string(),
        authored_host_node_id: authored_host_node_id.to_string(),
    };
    if !lowering.authored_press_targets.contains(&target) {
        lowering.authored_press_targets.push(target);
    }
}

fn pointer_listener_type(trigger_name: &str) -> Option<SceneMachineListenerType> {
    match trigger_name {
        "press" => Some(SceneMachineListenerType::Click),
        "press_in" => Some(SceneMachineListenerType::Down),
        "press_out" => Some(SceneMachineListenerType::Up),
        "hover" => Some(SceneMachineListenerType::Enter),
        "drag" => Some(SceneMachineListenerType::Drag),
        _ => None,
    }
}

fn control_action(row: DocumentRow<'_>) -> Option<&Map<String, Value>> {
    row_data(row)
        .and_then(|data| {
            data.get("view")
                .and_then(|view| view.get("controlAction"))
                .or_else(|| data.get("controlAction"))
        })
        .and_then(Value::as_object)
}

fn control_action_id(row: DocumentRow<'_>) -> Option<&str> {
    control_action(row)
        .and_then(|control_action| control_action.get("actionId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

#[allow(clippy::too_many_arguments)]
fn append_generated_host_event(
    lowering: &mut SceneAnimationLowering,
    occupied_ids: &mut HashSet<String>,
    host_artboard_id: &str,
    instantiate_on_nested_occurrence: bool,
    target_node_id: &str,
    trigger_name: &str,
    action_id: Option<&str>,
    listener_type: SceneMachineListenerType,
    instance_id: Option<&str>,
    diagnostic_node_id: &str,
) -> bool {
    let base = format!(
        "generated.nuxieInteraction.{}.{}",
        generated_id_part(target_node_id),
        generated_id_part(trigger_name),
    );
    let event_id = generated_host_interaction_event_id(target_node_id, trigger_name);
    let mut string_properties = vec![generated_event_property(
        &event_id,
        "nuxieTrigger",
        trigger_name,
    )];
    if let Some(action_id) = action_id {
        string_properties.push(generated_event_property(&event_id, "actionId", action_id));
    }
    string_properties.push(generated_event_property(
        &event_id,
        "componentId",
        target_node_id,
    ));
    if let Some(instance_id) = instance_id {
        string_properties.push(generated_event_property(
            &event_id,
            "instanceId",
            instance_id,
        ));
    }
    let event = SceneAnimationEvent {
        open_url: None,
        event_id: event_id.clone(),
        name: Some(GENERATED_HOST_INTERACTION_EVENT_NAME.to_string()),
        string_properties,
        value_properties: Vec::new(),
    };
    let listener = SceneStateMachineListener {
        listener_id: format!("{base}.listener"),
        name: None,
        target: SceneAnimationTarget::View {
            node_id: target_node_id.to_string(),
            role: SceneAnimationTargetRole::Shape,
        },
        listener_type,
        actions: vec![SceneMachineListenerAction::FireEvent {
            action_id: format!("{base}.listenerAction"),
            event_id: event_id.clone(),
        }],
    };
    let generated_ids = std::iter::once(event.event_id.clone())
        .chain(
            event
                .string_properties
                .iter()
                .map(|property| property.property_id.clone()),
        )
        .chain(std::iter::once(listener.listener_id.clone()))
        .chain(listener.actions.iter().map(|action| match action {
            SceneMachineListenerAction::FocusTarget { action_id }
            | SceneMachineListenerAction::Scripted { action_id, .. }
            | SceneMachineListenerAction::FireEvent { action_id, .. }
            | SceneMachineListenerAction::Trigger { action_id, .. }
            | SceneMachineListenerAction::Boolean { action_id, .. }
            | SceneMachineListenerAction::Number { action_id, .. }
            | SceneMachineListenerAction::ViewModelChange { action_id, .. }
            | SceneMachineListenerAction::ViewModelChangeFrom { action_id, .. }
            | SceneMachineListenerAction::ViewModelChangeInput { action_id, .. } => {
                action_id.clone()
            }
        }))
        .collect::<Vec<_>>();
    if let Some(collision) = generated_ids
        .iter()
        .find(|id| occupied_ids.contains(id.as_str()))
    {
        push_warning(
            &mut lowering.diagnostics,
            "animation.schema.duplicate_id",
            diagnostic_node_id,
            format!("$.document.nodes[{diagnostic_node_id}].id"),
            format!("Generated host interaction collides with animation identity '{collision}'."),
        );
        return false;
    }

    let existing_tree_index = lowering
        .animation_trees
        .iter()
        .position(|tree| tree.artboard_id.as_deref() == Some(host_artboard_id));
    let generated_machine_id = generated_host_interaction_machine_id(host_artboard_id);
    let existing_generated_machine = existing_tree_index.and_then(|tree_index| {
        lowering.animation_trees[tree_index]
            .state_machines
            .iter()
            .position(|machine| {
                machine.node_id == generated_machine_id
                    && machine.name.as_deref() == Some("Generated Nuxie Interaction")
            })
    });
    let generated_machine = existing_generated_machine.is_none().then(|| {
        generated_host_interaction_machine(
            host_artboard_id,
            listener.clone(),
            instantiate_on_nested_occurrence,
        )
    });
    if let Some(collision) = generated_machine
        .as_ref()
        .into_iter()
        .flat_map(state_machine_semantic_ids)
        .find(|id| occupied_ids.contains(id.as_str()))
    {
        push_warning(
            &mut lowering.diagnostics,
            "animation.schema.duplicate_id",
            diagnostic_node_id,
            format!("$.document.nodes[{diagnostic_node_id}].id"),
            format!(
                "Generated host interaction machine collides with animation identity '{collision}'."
            ),
        );
        return false;
    }

    let tree_index = if let Some(index) = existing_tree_index {
        index
    } else {
        let tree_id = format!("{host_artboard_id}::animation_tree");
        if occupied_ids.contains(&tree_id) {
            push_warning(
                &mut lowering.diagnostics,
                "animation.schema.duplicate_id",
                diagnostic_node_id,
                format!("$.document.nodes[{diagnostic_node_id}].id"),
                format!(
                    "Generated host interaction cannot create animation tree '{tree_id}' because that identity is occupied."
                ),
            );
            return false;
        }
        occupied_ids.insert(tree_id.clone());
        lowering.animation_trees.push(SceneAnimationTree {
            joysticks: Vec::new(),
            node_id: tree_id,
            artboard_id: Some(host_artboard_id.to_string()),
            default_state_machine_id: None,
            linear_animations: Vec::new(),
            events: Vec::new(),
            state_machines: Vec::new(),
            rig_constraints: Vec::new(),
            data_binds: Vec::new(),
        });
        lowering.animation_trees.len() - 1
    };
    occupied_ids.extend(generated_ids);
    let tree = &mut lowering.animation_trees[tree_index];
    tree.events.push(event);
    if let Some(generated_machine) = generated_machine {
        occupied_ids.extend(state_machine_semantic_ids(&generated_machine));
        tree.state_machines.push(generated_machine);
    } else if let Some(machine_index) = existing_generated_machine {
        tree.state_machines[machine_index].listeners.push(listener);
    }
    true
}

fn generated_event_property(
    event_id: &str,
    name: &str,
    value: &str,
) -> SceneAnimationEventStringProperty {
    SceneAnimationEventStringProperty {
        property_id: format!("{event_id}.property.{name}"),
        name: name.to_string(),
        value: value.to_string(),
    }
}

/// A screen without a state machine plays animation zero in Rive. When native
/// dispatch adds its player, keep that same timeline running on entry. The
/// animation state references the authored timeline, including its loop, speed,
/// work area and quantization; no second animation or runtime policy is needed.
fn compose_root_timeline_playback(tree: &SceneAnimationTree, machine: &mut SceneStateMachine) {
    let Some(animation) = tree.linear_animations.first() else {
        return;
    };
    let layer = &mut machine.layers[0];
    let entry = layer.states[0].node_id().to_string();
    let state_id = format!("{}.autoplay", machine.node_id);
    layer.states.push(SceneLayerState::Animation {
        base: generated_base(state_id.clone(), false),
        animation_id: animation.node_id.clone(),
        speed: 1.0,
    });
    layer.transitions.push(SceneStateTransition {
        node_id: format!("{}.autoplay.entry", machine.node_id),
        from_state_id: entry,
        to_state_id: state_id,
        conditions: Vec::new(),
        fire_actions: Vec::new(),
        mix: 0.0,
        mix_time_mode: SceneTransitionTimeMode::Milliseconds,
        exit_time: None,
        exit_time_mode: SceneTransitionTimeMode::Milliseconds,
        random_weight: 1.0,
        enable_exit_time: false,
        pause_on_exit: false,
        enable_early_exit: true,
        hold: false,
    });
}

fn generated_host_interaction_machine(
    artboard_id: &str,
    listener: SceneStateMachineListener,
    instantiate_on_nested_occurrence: bool,
) -> SceneStateMachine {
    let base = generated_host_interaction_machine_id(artboard_id);
    SceneStateMachine {
        node_id: base.clone(),
        name: Some("Generated Nuxie Interaction".to_string()),
        instantiate_on_nested_occurrence,
        inputs: Vec::new(),
        listeners: vec![listener],
        layers: vec![SceneStateMachineLayer {
            node_id: format!("{base}.layer"),
            name: Some("Host Interaction Events".to_string()),
            states: vec![
                generated_state_base(format!("{base}.entry"), false),
                generated_any_state(format!("{base}.any")),
                generated_exit_state(format!("{base}.exit")),
            ],
            transitions: Vec::new(),
        }],
    }
}

fn generated_host_interaction_machine_id(artboard_id: &str) -> String {
    format!(
        "generated.nuxieInteraction.{}",
        generated_id_part(artboard_id)
    )
}

#[derive(Clone)]
enum GeneratedTrigger {
    Pointer(SceneMachineListenerType),
    ArtboardStart,
}

fn start_animation_trigger(event_name: &str, host_kind: &str) -> Option<GeneratedTrigger> {
    match event_name {
        "press" => Some(GeneratedTrigger::Pointer(SceneMachineListenerType::Click)),
        "press_in" => Some(GeneratedTrigger::Pointer(SceneMachineListenerType::Down)),
        "press_out" => Some(GeneratedTrigger::Pointer(SceneMachineListenerType::Up)),
        "hover" => Some(GeneratedTrigger::Pointer(SceneMachineListenerType::Enter)),
        "start" | "$screen_shown" if host_kind == ARTBOARD_KIND => {
            Some(GeneratedTrigger::ArtboardStart)
        }
        _ => None,
    }
}

struct GeneratedMachineParams<'a> {
    handler_id: &'a str,
    action_id: &'a str,
    animation_id: &'a str,
    pointer_target_node_ids: Vec<String>,
    trigger: GeneratedTrigger,
    reverse: bool,
    restart: bool,
}

fn generated_start_animation_machine(params: GeneratedMachineParams<'_>) -> SceneStateMachine {
    let base = format!(
        "generated.startAnimation.{}.{}",
        generated_id_part(params.handler_id),
        generated_id_part(params.action_id)
    );
    let input_id = format!("{base}.input");
    let layer_id = format!("{base}.layer");
    let entry_state_id = format!("{base}.entry");
    let any_state_id = format!("{base}.any");
    let exit_state_id = format!("{base}.exit");
    let animation_state_id = format!("{base}.animation");
    let transition_id = format!("{base}.transition");

    let (inputs, listeners, from_state_id, conditions) = match params.trigger {
        GeneratedTrigger::Pointer(listener_type) => {
            let multiple_targets = params.pointer_target_node_ids.len() > 1;
            let listeners = params
                .pointer_target_node_ids
                .iter()
                .map(|node_id| {
                    let suffix = multiple_targets
                        .then(|| format!(".{}", generated_id_part(node_id)))
                        .unwrap_or_default();
                    SceneStateMachineListener {
                        listener_id: format!("{base}.listener{suffix}"),
                        name: None,
                        target: SceneAnimationTarget::View {
                            node_id: node_id.clone(),
                            role: SceneAnimationTargetRole::Shape,
                        },
                        listener_type: listener_type.clone(),
                        actions: vec![SceneMachineListenerAction::Trigger {
                            action_id: format!("{base}.listenerAction{suffix}"),
                            input_id: input_id.clone(),
                        }],
                    }
                })
                .collect();
            (
                vec![SceneStateMachineInput::Trigger {
                    input_id: input_id.clone(),
                    name: "Start animation".to_string(),
                }],
                listeners,
                any_state_id.clone(),
                vec![SceneStateTransitionCondition::Trigger { input_id }],
            )
        }
        // The Rust scene API owns no synthetic artboard pointer target. A
        // screen-start journey is therefore represented by the machine's own
        // entry transition, which is the native live-run lifecycle event.
        GeneratedTrigger::ArtboardStart => {
            (Vec::new(), Vec::new(), entry_state_id.clone(), Vec::new())
        }
    };

    SceneStateMachine {
        node_id: base,
        name: Some("Generated Start Animation".to_string()),
        instantiate_on_nested_occurrence: false,
        inputs,
        listeners,
        layers: vec![SceneStateMachineLayer {
            node_id: layer_id,
            name: Some("Start Animation".to_string()),
            states: vec![
                generated_state_base(entry_state_id, false),
                generated_any_state(any_state_id),
                generated_exit_state(exit_state_id),
                SceneLayerState::Animation {
                    base: generated_base(animation_state_id, params.restart),
                    animation_id: params.animation_id.to_string(),
                    speed: if params.reverse { -1.0 } else { 1.0 },
                },
            ],
            transitions: vec![SceneStateTransition {
                node_id: transition_id,
                from_state_id,
                to_state_id: format!(
                    "generated.startAnimation.{}.{}.animation",
                    generated_id_part(params.handler_id),
                    generated_id_part(params.action_id)
                ),
                conditions,
                fire_actions: Vec::new(),
                mix: 0.0,
                mix_time_mode: SceneTransitionTimeMode::Milliseconds,
                exit_time: None,
                exit_time_mode: SceneTransitionTimeMode::Milliseconds,
                random_weight: 1.0,
                enable_exit_time: false,
                pause_on_exit: false,
                enable_early_exit: true,
                hold: false,
            }],
        }],
    }
}

fn generated_state_base(node_id: String, reset: bool) -> SceneLayerState {
    SceneLayerState::Entry(generated_base(node_id, reset))
}

fn generated_any_state(node_id: String) -> SceneLayerState {
    SceneLayerState::Any(generated_base(node_id, false))
}

fn generated_exit_state(node_id: String) -> SceneLayerState {
    SceneLayerState::Exit(generated_base(node_id, false))
}

fn generated_base(node_id: String, reset: bool) -> SceneLayerStateBase {
    SceneLayerStateBase {
        node_id,
        random: false,
        reset,
        fire_actions: Vec::new(),
    }
}

fn generated_id_part(value: &str) -> String {
    let mut output = value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                ch
            } else {
                '_'
            }
        })
        .collect::<String>();
    while output.contains("__") {
        output = output.replace("__", "_");
    }
    let output = output.trim_matches('_');
    if output.is_empty() {
        "unnamed".to_string()
    } else {
        output.to_string()
    }
}

fn row_kind(row: DocumentRow<'_>) -> &str {
    document_node_kind(row.kind, row.node_type)
}

fn row_data(row: DocumentRow<'_>) -> Option<&Map<String, Value>> {
    row.data.as_object()
}

fn start_animation_action(row: DocumentRow<'_>) -> Option<&Map<String, Value>> {
    let action = row_data(row)?.get("action")?.as_object()?;
    (action.get("type").and_then(Value::as_str) == Some("start_animation")).then_some(action)
}

fn is_enabled_pressable(row: DocumentRow<'_>) -> bool {
    row_data(row)
        .and_then(|data| data.get("view"))
        .and_then(Value::as_object)
        .is_some_and(|view| {
            view.get("systemId").and_then(Value::as_str) == Some("Pressable")
                && view
                    .get("props")
                    .and_then(Value::as_object)
                    .and_then(|props| props.get("disabled"))
                    .and_then(Value::as_bool)
                    != Some(true)
        })
}

fn view_disabled(row: DocumentRow<'_>) -> bool {
    row_data(row)
        .and_then(|data| data.get("view"))
        .and_then(Value::as_object)
        .and_then(|view| view.get("props"))
        .and_then(Value::as_object)
        .and_then(|props| props.get("disabled"))
        .and_then(Value::as_bool)
        == Some(true)
}

fn scene_view_has_primary_pointer_hit_shape(view: &SceneView) -> bool {
    if view.text_value.is_some()
        || view.image_asset_id.is_some()
        || view.picture.as_ref().is_some_and(|picture| picture.key().is_some())
    {
        return false;
    }
    !view.border_width.as_ref().is_some_and(|edges| {
        [edges.top, edges.right, edges.bottom, edges.left]
            .into_iter()
            .flatten()
            .any(|width| width.is_finite() && width > 0.0)
    })
}

fn view_identity_string<'a>(row: DocumentRow<'a>, key: &str) -> Option<&'a str> {
    let data = row_data(row)?;
    data.get(key)
        .and_then(Value::as_str)
        .or_else(|| {
            data.get("view")
                .and_then(Value::as_object)
                .and_then(|view| view.get(key))
                .and_then(Value::as_str)
        })
        .or_else(|| {
            data.get("view")
                .and_then(Value::as_object)
                .and_then(|view| view.get("props"))
                .and_then(Value::as_object)
                .and_then(|props| props.get(key))
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn view_hidden(row: DocumentRow<'_>) -> bool {
    row_data(row)
        .and_then(|data| data.get("view"))
        .and_then(Value::as_object)
        .and_then(|view| view.get("hidden"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn view_or_ancestor_instance_id(
    node_id: &str,
    rows_by_id: &HashMap<&str, DocumentRow<'_>>,
) -> Option<String> {
    visit_view_ancestors(node_id, rows_by_id, |row| {
        view_identity_string(row, "instanceId")
            .or_else(|| view_identity_string(row, "vmInstanceId"))
            .map(str::to_string)
    })
}

fn view_or_ancestor_hidden(node_id: &str, rows_by_id: &HashMap<&str, DocumentRow<'_>>) -> bool {
    visit_view_ancestors(node_id, rows_by_id, |row| view_hidden(row).then_some(())).is_some()
}

fn visit_view_ancestors<'a, T>(
    node_id: &'a str,
    rows_by_id: &'a HashMap<&'a str, DocumentRow<'a>>,
    mut visit: impl FnMut(DocumentRow<'a>) -> Option<T>,
) -> Option<T> {
    let mut current_id = Some(node_id);
    let mut visited = HashSet::new();
    while let Some(id) = current_id {
        if !visited.insert(id) {
            return None;
        }
        let row = rows_by_id.get(id).copied()?;
        if row_kind(row) == VIEW_KIND {
            if let Some(value) = visit(row) {
                return Some(value);
            }
        }
        current_id = row.parent_id;
    }
    None
}

fn children_of_kind<'a>(
    children_by_parent_id: &'a HashMap<&str, Vec<DocumentRow<'a>>>,
    parent_id: &str,
    kind: &str,
) -> Vec<DocumentRow<'a>> {
    children_by_parent_id
        .get(parent_id)
        .into_iter()
        .flatten()
        .copied()
        .filter(|row| row_kind(*row) == kind)
        .collect()
}

fn compare_rows(left: &DocumentRow<'_>, right: &DocumentRow<'_>) -> std::cmp::Ordering {
    left.order_key
        .unwrap_or("")
        .cmp(right.order_key.unwrap_or(""))
        .then_with(|| left.id.cmp(right.id))
}

fn containing_artboard_id(
    node_id: &str,
    rows_by_id: &HashMap<&str, DocumentRow<'_>>,
) -> Option<String> {
    let mut current_id = Some(node_id);
    let mut visited = HashSet::new();
    while let Some(id) = current_id {
        if !visited.insert(id) {
            return None;
        }
        if let Some(artboard_id) = id
            .strip_suffix("::view_tree")
            .or_else(|| id.strip_suffix("::animation_tree"))
        {
            if rows_by_id
                .get(artboard_id)
                .is_some_and(|row| row_kind(*row) == ARTBOARD_KIND)
            {
                return Some(artboard_id.to_string());
            }
        }
        let row = rows_by_id.get(id)?;
        if row_kind(*row) == ARTBOARD_KIND {
            return Some(id.to_string());
        }
        current_id = row.parent_id;
    }
    None
}

fn push_warning(
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
    code: &str,
    node_id: &str,
    path: String,
    message: impl Into<String>,
) {
    diagnostics.push(SceneAnimationLoweringDiagnostic {
        code: code.to_string(),
        severity: "warning".to_string(),
        node_id: node_id.to_string(),
        path,
        message: message.into(),
    });
}

fn push_error(
    diagnostics: &mut Vec<SceneAnimationLoweringDiagnostic>,
    code: &str,
    node_id: &str,
    path: String,
    message: impl Into<String>,
) {
    diagnostics.push(SceneAnimationLoweringDiagnostic {
        code: code.to_string(),
        severity: "error".to_string(),
        node_id: node_id.to_string(),
        path,
        message: message.into(),
    });
}

fn animation_tree_semantic_ids(
    tree: &crate::animation_lowering::SceneAnimationTree,
) -> impl Iterator<Item = String> + '_ {
    std::iter::once(tree.node_id.clone())
        .chain(
            tree.linear_animations
                .iter()
                .map(|item| item.node_id.clone()),
        )
        .chain(tree.events.iter().flat_map(|item| {
            std::iter::once(item.event_id.clone()).chain(
                item.string_properties
                    .iter()
                    .map(|property| property.property_id.clone()),
            )
        }))
        .chain(
            tree.state_machines
                .iter()
                .flat_map(state_machine_semantic_ids),
        )
        .chain(tree.data_binds.iter().map(|item| item.node_id.clone()))
}

fn listener_semantic_ids(listener: &SceneStateMachineListener) -> impl Iterator<Item = String> + '_ {
            std::iter::once(listener.listener_id.clone()).chain(listener.actions.iter().map(
                |action| match action {
                    SceneMachineListenerAction::FocusTarget { action_id }
            | SceneMachineListenerAction::Scripted { action_id, .. }
                    | SceneMachineListenerAction::Trigger { action_id, .. }
                    | SceneMachineListenerAction::Boolean { action_id, .. }
                    | SceneMachineListenerAction::Number { action_id, .. }
                    | SceneMachineListenerAction::FireEvent { action_id, .. }
                    | SceneMachineListenerAction::ViewModelChange { action_id, .. }
                    | SceneMachineListenerAction::ViewModelChangeFrom { action_id, .. }
            | SceneMachineListenerAction::ViewModelChangeInput { action_id, .. } => {
                        action_id.clone()
                    }
                },
            ))

}

fn state_machine_semantic_ids(machine: &SceneStateMachine) -> impl Iterator<Item = String> + '_ {
    std::iter::once(machine.node_id.clone())
        .chain(
            machine
                .inputs
                .iter()
                .map(|input| input.input_id().to_string()),
        )
        .chain(machine.listeners.iter().flat_map(listener_semantic_ids))
        .chain(machine.layers.iter().flat_map(|layer| {
            std::iter::once(layer.node_id.clone())
                .chain(layer.states.iter().map(|state| state.node_id().to_string()))
                .chain(
                    layer
                        .transitions
                        .iter()
                        .map(|transition| transition.node_id.clone()),
                )
        }))
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::animation_lowering::{lower_document_animations, SceneAnimationProperty};
    use crate::document_lowering::{
        lower_document, lower_document_for_compatibility_animation_projection, DesignSystemSource,
        DocumentEnvironment,
    };

    fn row(value: &Value) -> DocumentRow<'_> {
        DocumentRow {
            id: value["id"].as_str().expect("row id"),
            parent_id: value.get("parentId").and_then(Value::as_str),
            order_key: value.get("orderKey").and_then(Value::as_str),
            kind: value.get("kind").and_then(Value::as_str),
            node_type: value.get("type").and_then(Value::as_str),
            name: value.get("name").and_then(Value::as_str),
            data: &value["data"],
        }
    }

    fn base_nodes() -> Vec<Value> {
        vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard" } }),
            json!({ "id": "screen::view_tree", "parentId": "screen", "orderKey": "2", "kind": "view_tree", "type": "view_tree", "data": { "kind": "view_tree" } }),
            json!({ "id": "cta", "parentId": "screen::view_tree", "orderKey": "3", "kind": "view", "type": "view", "data": { "kind": "view", "controlAction": { "actionId": "action.cta", "behavior": { "kind": "declarative", "program": [{ "type": "emit", "eventName": "continue_tapped" }] } }, "view": { "id": "cta", "systemId": "Pressable" } } }),
            json!({ "id": "screen::animation_tree", "parentId": "screen", "orderKey": "4", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "animation.fade", "parentId": "screen::animation_tree", "orderKey": "5", "kind": "linear_animation", "type": "linear_animation", "data": { "kind": "linear_animation", "fps": 60, "duration": 60, "speed": 1, "loopValue": 0 } }),
        ]
    }

    #[test]
    fn native_text_input_gets_missing_dispatch_listeners_without_duplicates() {
        for authored in [vec![], vec!["keyboard"], vec!["keydown"], vec!["keyup"], vec!["textInput"], vec!["keyboard", "textInput"]] {
            let mut nodes = base_nodes();
            nodes.iter_mut().find(|node| node["id"] == "screen").unwrap()["data"]["canvas"] = json!({"dimensions":{"width":320,"height":240}});
            let input = nodes.iter_mut().find(|node| node["id"] == "cta").unwrap();
            input["data"] = json!({"kind":"view", "viewKind":"content", "view": {"type": "View", "systemId": "TextInput",
                "props": {"value": "Hello", "style": {"width": 200, "height": 40}}}});
            nodes.push(json!({"id":"input-machine", "parentId":"screen::animation_tree",
                "kind":"state_machine", "data":{"listeners": authored.iter().map(|kind| json!({
                    "id":format!("authored-{kind}"), "targetObjectKey":"view_input/cta",
                    "listenerType":kind, "actions":[]
                })).collect::<Vec<_>>()}}));
            nodes.push(json!({"id":"input-layer", "parentId":"input-machine", "kind":"state_machine_layer", "data":{}}));
            for kind in ["entry", "any", "exit"] {
                nodes.push(json!({"id":format!("input-{kind}"), "parentId":"input-layer", "kind":"layer_state", "data":{"type":kind}}));
            }
            let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());
            assert!(lowered.animation_diagnostics.is_empty(), "{:?}", lowered.animation_diagnostics);
            assert!(lowered.scene_views.iter().any(|view| view.node_id == "cta"), "input reaches the scene compiler");
            let machine = lowered.animation_trees.iter().flat_map(|tree| &tree.state_machines)
                .find(|machine| machine.node_id == "input-machine").unwrap();
            let target = SceneAnimationTarget::View { node_id: "cta".into(), role: SceneAnimationTargetRole::TextInput };
            for kind in [SceneMachineListenerType::Keyboard, SceneMachineListenerType::TextInput] {
                assert_eq!(machine.listeners.iter().filter(|listener| listener.target == target && (listener.listener_type == kind || (kind == SceneMachineListenerType::Keyboard && matches!(listener.listener_type, SceneMachineListenerType::KeyDown | SceneMachineListenerType::KeyUp)))).count(),
                    1, "exactly one native {kind:?} registration; authored={authored:?}");
            }
            for kind in &authored {
                assert!(machine.listeners.iter().any(|listener| listener.listener_id == format!("authored-{kind}")),
                    "preserve the authored listener, do not replace it");
            }
        }
    }

    #[test]
    fn native_text_input_dispatch_creates_one_player_for_two_inputs() {
        let mut nodes = base_nodes();
        nodes.truncate(4);
        nodes[3]["data"] = json!({"kind":"view", "view":{"type":"View", "systemId":"TextInput", "props":{"value":"First"}}});
        let mut second = nodes[3].clone();
        second["id"] = json!("second-input");
        second["orderKey"] = json!("4");
        nodes.push(second);
        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());
        assert!(lowered.animation_diagnostics.is_empty(), "{:?}", lowered.animation_diagnostics);
        let tree = lowered.animation_trees.iter().find(|t| t.artboard_id.as_deref() == Some("screen")).unwrap();
        assert_eq!(tree.state_machines.len(), 1);
        for node_id in ["cta", "second-input"] {
            let target = SceneAnimationTarget::View { node_id: node_id.into(), role: SceneAnimationTargetRole::TextInput };
            for kind in [SceneMachineListenerType::Keyboard, SceneMachineListenerType::TextInput] {
                assert_eq!(tree.state_machines[0].listeners.iter().filter(|l| l.target == target && l.listener_type == kind).count(), 1);
            }
        }
    }

    #[test]
    fn native_text_input_dispatch_omits_display_none_inputs() {
        let mut nodes = base_nodes();
        nodes.truncate(4);
        nodes[3]["data"] = json!({"kind":"view", "view":{"type":"View", "systemId":"TextInput", "props":{"value":"Hello", "style":{"display":"none"}}}});
        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());
        assert!(lowered.animation_diagnostics.is_empty(), "{:?}", lowered.animation_diagnostics);
        assert!(lowered.animation_trees.iter().flat_map(|t| &t.state_machines)
            .all(|m| m.listeners.is_empty()), "hidden input has no mounted target; views={:?}", lowered.scene_views);
    }

    #[test]
    fn native_text_input_dispatch_preserves_root_linear_animation() {
        let mut nodes = base_nodes();
        nodes[3]["data"] = json!({"kind":"view", "view":{"type":"View", "systemId":"TextInput", "props":{"value":"Hello"}}});
        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());
        assert!(lowered.animation_diagnostics.is_empty(), "{:?}", lowered.animation_diagnostics);
        let tree = lowered.animation_trees.iter().find(|t| t.artboard_id.as_deref() == Some("screen")).unwrap();
        assert_eq!(tree.linear_animations.len(), 1);
        assert_eq!(tree.linear_animations[0].node_id, "animation.fade");
        assert_eq!(tree.state_machines.len(), 1);
        assert!(tree.state_machines[0].layers[0].states.iter().any(|state|
            matches!(state, SceneLayerState::Animation { animation_id, .. } if animation_id == "animation.fade")));
    }

    #[test]
    fn list_item_text_input_dispatch_does_not_start_its_root_timeline() {
        let mut fixture: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/projection-corpus.json"
        ))
        .expect("projection corpus fixture parses");
        let nodes = fixture["document"]["nodes"].as_array_mut().unwrap();
        let products = nodes.iter_mut().find(|node| node["id"] == "products").unwrap();
        products["data"]["view"]["body"]["nodes"] = json!([{
            "id": "item-input", "type": "View", "systemId": "TextInput",
            "props": {"value": "Hello", "style": {"width": 120, "height": 40}}
        }]);
        nodes.push(json!({
            "id": "products::animation_tree", "parentId": "products",
            "kind": "animation_tree", "data": {}
        }));
        nodes.push(json!({
            "id": "item-animation", "parentId": "products::animation_tree",
            "kind": "linear_animation",
            "data": {"fps": 60, "duration": 60, "speed": 1, "loopValue": 0}
        }));

        let lowered = lower_document(&source(nodes), &DocumentEnvironment::default());
        assert!(lowered.animation_diagnostics.is_empty(), "{:?}", lowered.animation_diagnostics);
        let tree = lowered.animation_trees.iter()
            .find(|tree| tree.artboard_id.as_deref() == Some("nuxie_list_item_products"))
            .expect("the list item has its own animation tree");
        assert_eq!(tree.linear_animations.len(), 1);
        assert_eq!(tree.linear_animations[0].node_id, "item-animation");
        assert_eq!(tree.state_machines.len(), 1);
        let machine = &tree.state_machines[0];
        let input = lowered.scene_views.iter()
            .find(|view| view.artboard_id == "nuxie_list_item_products"
                && crate::rive_scene::rive_scene_is_text_input_component(view.component_type.as_deref()))
            .expect("the input reaches the list item artboard");
        let target = SceneAnimationTarget::View {
            node_id: input.node_id.clone(), role: SceneAnimationTargetRole::TextInput,
        };
        for kind in [SceneMachineListenerType::Keyboard, SceneMachineListenerType::TextInput] {
            assert_eq!(machine.listeners.iter()
                .filter(|listener| listener.target == target && listener.listener_type == kind).count(),
                1, "the item player still dispatches {kind:?}");
        }
        assert!(machine.layers.iter().flat_map(|layer| &layer.states)
            .all(|state| !matches!(state, SceneLayerState::Animation { .. })),
            "a Rive list does not autoplay a bare item timeline");
    }

    #[test]
    fn component_root_timeline_conflict_names_its_animation_tree() {
        let mut nodes = base_nodes();
        nodes[1]["data"]["isComponent"] = json!(true);
        nodes[3]["data"] = json!({"kind":"view", "view":{"type":"View", "systemId":"TextInput", "props":{"value":"Hello"}}});
        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());
        assert!(lowered.animation_diagnostics.iter().any(|d| d.severity == "error"
            && d.code == "animation.nested_dispatch.linear_animation_conflict" && d.node_id == "screen::animation_tree"));
    }

    #[test]
    fn native_text_input_dispatch_uses_nested_players_and_dedupes_all_of_them() {
        for already_registered in [false, true] {
            let mut nodes = nested_pointer_dispatch_nodes();
            nodes.iter_mut().find(|n| n["id"] == "button-fill").unwrap()["data"]["view"]["systemId"] = json!("TextInput");
            let machine = nodes.iter_mut().find(|n| n["id"] == "button-interaction").unwrap();
            machine["data"]["instantiateOnNestedOccurrence"] = json!(false);
            machine["data"]["listeners"] = json!([]);
            if already_registered {
                for (id, listeners) in [("nested-first", json!([])), ("nested-second", json!([
                    {"id":"authored-keyboard", "targetObjectKey":"view_input/button-fill", "listenerType":"keyboard", "actions":[]},
                    {"id":"authored-text", "targetObjectKey":"view_input/button-fill", "listenerType":"textInput", "actions":[]}
                ]))] {
                    nodes.push(json!({"id":id,"parentId":"button-component::animation_tree","kind":"state_machine",
                        "data":{"instantiateOnNestedOccurrence":true,"listeners":listeners}}));
                    nodes.push(json!({"id":format!("{id}-layer"),"parentId":id,"kind":"state_machine_layer","data":{}}));
                    for kind in ["entry","any","exit"] {
                        nodes.push(json!({"id":format!("{id}-{kind}"),"parentId":format!("{id}-layer"),"kind":"layer_state","data":{"type":kind}}));
                    }
                }
            }
            let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());
            assert!(lowered.animation_diagnostics.is_empty(), "{:?}", lowered.animation_diagnostics);
            let tree = lowered.animation_trees.iter().find(|t| t.artboard_id.as_deref() == Some("button-component")).unwrap();
            let dormant = tree.state_machines.iter().find(|m| m.node_id == "button-interaction").unwrap();
            assert!(dormant.listeners.is_empty(), "do not attach input listeners to a dormant authored machine");
            let listeners = tree.state_machines.iter().filter(|m| m.instantiate_on_nested_occurrence)
                .flat_map(|m| &m.listeners).collect::<Vec<_>>();
            for kind in [SceneMachineListenerType::Keyboard, SceneMachineListenerType::TextInput] {
                assert_eq!(listeners.iter().filter(|l| l.listener_type == kind).count(), 1,
                    "exactly one registration across playing machines; authored={already_registered}");
            }
            if already_registered {
                assert!(listeners.iter().any(|l| l.listener_id == "authored-keyboard"));
                assert!(listeners.iter().any(|l| l.listener_id == "authored-text"));
            }
            let screen = lowered.animation_trees.iter().find(|t| t.artboard_id.as_deref() == Some("screen")).unwrap();
            assert_eq!(screen.state_machines[0].node_id, "generated.nuxieNestedDispatch.screen");
        }
    }

    #[test]
    fn press_focus_joins_the_selected_machine_and_leaves_other_machines_alone() {
        for selected in [None, Some("second")] {
            let mut lowering = SceneAnimationLowering::default();
            let listener = SceneStateMachineListener {
                listener_id: "existing".into(), name: None,
                target: SceneAnimationTarget::View { node_id: "button".into(), role: SceneAnimationTargetRole::Shape },
                listener_type: SceneMachineListenerType::Down, actions: vec![],
            };
            let mut first = generated_host_interaction_machine("screen", listener.clone(), false);
            first.node_id = "first".into(); first.listeners.clear();
            let mut second = first.clone(); second.node_id = "second".into();
            lowering.animation_trees.push(SceneAnimationTree {
                joysticks: Vec::new(),
                node_id: "tree".into(), artboard_id: Some("screen".into()),
                default_state_machine_id: selected.map(str::to_owned),
                linear_animations: vec![], events: vec![], rig_constraints: Vec::new(), data_binds: vec![], state_machines: vec![first, second],
            });
            let view = SceneView { node_id: "button".into(), artboard_id: "screen".into(), focusable: true, ..Default::default() };
            append_generated_press_focus(&[view], &mut lowering);
            let machines = &lowering.animation_trees[0].state_machines;
            assert_eq!(machines.len(), 2);
            let expected = if selected.is_some() { 1 } else { 0 };
            assert_eq!(machines[expected].listeners.len(), 1);
            assert!(machines[1 - expected].listeners.is_empty());
            assert!(matches!(machines[expected].listeners[0].actions.as_slice(), [SceneMachineListenerAction::FocusTarget { .. }]));
            assert!(is_generated_press_focus(&machines[expected].listeners[0]));
        }
    }

    #[test]
    fn only_the_generated_press_focus_is_one() {
        let view = SceneView { node_id: "card".into(), artboard_id: "screen".into(), focusable: true, ..Default::default() };
        let mut lowering = SceneAnimationLowering::default();
        append_generated_press_focus(&[view], &mut lowering);
        let generated = lowering.animation_trees[0].state_machines[0].listeners[0].clone();
        assert!(is_generated_press_focus(&generated));
        let focus = || SceneMachineListenerAction::FocusTarget { action_id: "focus".into() };
        let fire = || SceneMachineListenerAction::FireEvent { action_id: "fire".into(), event_id: "event".into() };
        let with = |id: &str, actions: Vec<SceneMachineListenerAction>| SceneStateMachineListener {
            listener_id: id.into(), actions, ..generated.clone()
        };
        // An authored listener whose one action is a focus is not generated.
        assert!(!is_generated_press_focus(&with("authored.focus", vec![focus()])));
        // The generated id with any other actions is not the press focus.
        assert!(!is_generated_press_focus(&with(generated.listener_id.as_str(), vec![focus(), fire()])));
        assert!(!is_generated_press_focus(&with(generated.listener_id.as_str(), vec![fire()])));
        assert!(!is_generated_press_focus(&with(generated.listener_id.as_str(), vec![])));
    }

    fn source(nodes: &[Value]) -> DocumentSource<'_> {
        DocumentSource {
            project_data: None,
            design_system: DesignSystemSource::default(),
            rows: nodes.iter().map(row).collect(),
        }
    }

    fn nested_pointer_dispatch_nodes() -> Vec<Value> {
        vec![
            json!({ "id": "root", "orderKey": "0", "kind": "root", "type": "root", "data": { "kind": "root" } }),
            json!({ "id": "screen", "parentId": "root", "orderKey": "1", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard", "isComponent": false, "canvas": { "dimensions": { "width": 320, "height": 180 } } } }),
            json!({ "id": "screen::view_tree", "parentId": "screen", "orderKey": "2", "kind": "view_tree", "type": "view_tree", "data": { "kind": "view_tree" } }),
            json!({
                "id": "button-instance",
                "parentId": "screen::view_tree",
                "orderKey": "3",
                "kind": "view",
                "type": "view",
                "data": {
                    "kind": "view",
                    "viewKind": "component",
                    "componentArtboardId": "button-component",
                    "childVmRefPath": "vm.button",
                    "dataBindings": [],
                    "inputBindings": [],
                    "initialOverrides": [],
                    "view": {
                        "id": "button-instance",
                        "type": "View",
                        "systemId": "ButtonComponent",
                        "props": { "style": { "x": 20, "y": 20, "width": 200, "height": 56 } }
                    }
                }
            }),
            json!({ "id": "button-component", "parentId": "root", "orderKey": "4", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard", "isComponent": true, "canvas": { "dimensions": { "width": 200, "height": 56 } } } }),
            json!({ "id": "button-component::view_tree", "parentId": "button-component", "orderKey": "5", "kind": "view_tree", "type": "view_tree", "data": { "kind": "view_tree" } }),
            json!({
                "id": "button-fill",
                "parentId": "button-component::view_tree",
                "orderKey": "6",
                "kind": "view",
                "type": "view",
                "data": {
                    "kind": "view",
                    "view": {
                        "id": "button-fill",
                        "type": "View",
                        "systemId": "View",
                        "props": { "style": { "width": 200, "height": 56, "backgroundColor": "#2563eb" } }
                    }
                }
            }),
            json!({ "id": "button-component::animation_tree", "parentId": "button-component", "orderKey": "7", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({
                "id": "button-interaction",
                "parentId": "button-component::animation_tree",
                "orderKey": "8",
                "kind": "state_machine",
                "type": "state_machine",
                "name": "Interaction",
                "data": {
                    "kind": "state_machine",
                    "instantiateOnNestedOccurrence": true,
                    "inputs": [],
                    "listeners": [{
                        "id": "button-down",
                        "targetObjectKey": "button-fill",
                        "listenerType": "down",
                        "actions": []
                    }]
                }
            }),
            json!({ "id": "button-layer", "parentId": "button-interaction", "orderKey": "9", "kind": "state_machine_layer", "type": "state_machine_layer", "name": "Interaction", "data": { "kind": "state_machine_layer" } }),
            json!({ "id": "button-entry", "parentId": "button-layer", "orderKey": "a", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "entry" } }),
            json!({ "id": "button-any", "parentId": "button-layer", "orderKey": "b", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "any" } }),
            json!({ "id": "button-exit", "parentId": "button-layer", "orderKey": "c", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "exit" } }),
        ]
    }

    fn generated_component_press_nodes() -> Vec<Value> {
        let mut nodes = nested_pointer_dispatch_nodes();
        nodes.retain(|node| {
            !matches!(
                node["id"].as_str(),
                Some(
                    "button-component::animation_tree"
                        | "button-interaction"
                        | "button-layer"
                        | "button-entry"
                        | "button-any"
                        | "button-exit"
                )
            )
        });
        nodes
            .iter_mut()
            .find(|node| node["id"] == "screen")
            .expect("screen artboard")["data"]["viewModelDefaults"] =
            json!({ "viewModelId": "vm.root", "instanceId": "vmi.root" });
        let component = nodes
            .iter_mut()
            .find(|node| node["id"] == "button-component")
            .expect("component artboard");
        component["data"]["viewModelDefaults"] =
            json!({ "viewModelId": "vm.button", "instanceId": "vmi.button" });
        component["data"]["componentProps"] = json!({
            "pressed": { "type": "boolean", "defaultValue": false, "engineOwned": true },
            "hovered": { "type": "boolean", "defaultValue": false, "engineOwned": true },
            "focused": { "type": "boolean", "defaultValue": false, "engineOwned": true },
            "disabled": { "type": "boolean", "defaultValue": false }
        });
        nodes.push(json!({
            "id": "button-border-shell",
            "parentId": "button-component::view_tree",
            "orderKey": "5a",
            "kind": "view",
            "type": "view",
            "data": {
                "kind": "view",
                "view": {
                    "id": "button-border-shell",
                    "type": "View",
                    "systemId": "View",
                    "props": { "style": {
                        "width": 200,
                        "height": 56,
                        "backgroundColor": "#2563eb",
                        "borderColor": "#ffffff",
                        "borderWidth": 1
                    } }
                }
            }
        }));
        nodes.extend([
            json!({
                "id": "vm.root", "parentId": "root", "orderKey": "v0",
                "kind": "view_model", "type": "view_model",
                "data": { "kind": "view_model", "viewModelPathId": 101, "properties": {
                    "button": { "type": "viewModel", "propertyId": 1, "viewModelId": "vm.button" }
                }}
            }),
            json!({
                "id": "vm.button", "parentId": "root", "orderKey": "v1",
                "kind": "view_model", "type": "view_model",
                "data": { "kind": "view_model", "viewModelPathId": 103, "properties": {
                    "pressed": { "type": "boolean", "propertyId": 2, "defaultValue": false },
                    "hovered": { "type": "boolean", "propertyId": 3, "defaultValue": false },
                    "focused": { "type": "boolean", "propertyId": 4, "defaultValue": false },
                    "disabled": { "type": "boolean", "propertyId": 5, "defaultValue": false }
                }}
            }),
            json!({
                "id": "vmi.button", "parentId": "vm.button", "orderKey": "v2",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": {
                    "pressed": false, "hovered": false, "focused": false, "disabled": false
                }}
            }),
            json!({
                "id": "vmi.root", "parentId": "vm.root", "orderKey": "v3",
                "kind": "view_model_instance", "type": "view_model_instance",
                "data": { "kind": "view_model_instance", "values": {
                    "button": { "vmInstanceId": "vmi.button" }
                }}
            }),
        ]);
        nodes
    }

    #[test]
    fn component_interaction_props_generate_one_nested_press_machine() {
        let nodes = generated_component_press_nodes();
        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());

        assert!(
            lowered.animation_diagnostics.is_empty(),
            "diagnostics={:?}",
            lowered.animation_diagnostics
        );
        let tree = lowered
            .animation_trees
            .iter()
            .find(|tree| tree.artboard_id.as_deref() == Some("button-component"))
            .expect("generated component animation tree");
        assert_eq!(tree.state_machines.len(), 1);
        let machine = &tree.state_machines[0];
        assert_eq!(
            machine.name.as_deref(),
            Some("Generated Nuxie Component Press")
        );
        assert!(machine.instantiate_on_nested_occurrence);
        assert!(machine.inputs.is_empty());
        assert_eq!(machine.layers.len(), 1);
        assert_eq!(machine.layers[0].states.len(), 3);
        assert!(machine.layers[0].transitions.is_empty());
        assert_eq!(
            machine
                .listeners
                .iter()
                .map(|listener| listener.listener_type.clone())
                .collect::<Vec<_>>(),
            vec![
                SceneMachineListenerType::Enter,
                SceneMachineListenerType::Exit,
                SceneMachineListenerType::Down,
                SceneMachineListenerType::Up,
            ]
        );
        assert!(machine.listeners.iter().all(|listener| matches!(
            &listener.target,
            SceneAnimationTarget::View { node_id, role: SceneAnimationTargetRole::Shape }
                if node_id == "button-fill"
        )));
        assert_eq!(
            machine
                .listeners
                .iter()
                .map(|listener| listener.actions.len())
                .collect::<Vec<_>>(),
            [1, 2, 1, 1]
        );
        assert_eq!(lowered.converters.len(), 1);
        assert_eq!(
            lowered.converters[0].node_id,
            "generated.nuxieComponentPress.button-component.disabled.not"
        );
        assert!(matches!(
            lowered.converters[0].kind,
            SceneDataConverterKind::BooleanNot
        ));
        for action in machine
            .listeners
            .iter()
            .flat_map(|listener| &listener.actions)
        {
            let SceneMachineListenerAction::ViewModelChange { value, guard, .. } = action else {
                panic!("generated component press actions are Boolean VM writes");
            };
            match value {
                crate::animation_lowering::SceneViewModelChangeValue::Boolean(true) => assert!(
                    matches!(
                        guard,
                        Some(SceneViewModelChangeGuard {
                            disabled_source,
                            boolean_not_converter_id,
                        }) if disabled_source.property_id == 5
                            && boolean_not_converter_id
                                == "generated.nuxieComponentPress.button-component.disabled.not"
                    ),
                    "true writes must be disabled-guarded",
                ),
                crate::animation_lowering::SceneViewModelChangeValue::Boolean(false) => assert!(
                    guard.is_none(),
                    "release/exit false writes must remain unconditional cleanup"
                ),
                _ => panic!("generated component press actions are Boolean VM writes"),
            }
        }
        assert!(lowered.animation_trees.iter().any(|tree| {
            tree.artboard_id.as_deref() == Some("screen")
                && tree.state_machines.iter().any(|machine| {
                    machine.name.as_deref() == Some(GENERATED_NESTED_DISPATCH_MACHINE_NAME)
                })
        }));
    }

    #[test]
    fn component_press_generation_fails_closed_without_a_root_hit_view() {
        let mut nodes = generated_component_press_nodes();
        nodes.retain(|node| node["id"] != "button-fill");

        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());

        assert!(lowered.animation_diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "animation.component_press.hit_target_missing"
                && diagnostic.node_id == "button-component"
        }));
        assert!(!lowered.animation_trees.iter().any(|tree| {
            tree.artboard_id.as_deref() == Some("button-component")
                && tree.state_machines.iter().any(|machine| {
                    machine.name.as_deref() == Some(GENERATED_COMPONENT_PRESS_MACHINE_NAME)
                })
        }));
    }

    #[test]
    fn component_press_generation_fails_closed_on_generated_identity_collision() {
        let mut nodes = generated_component_press_nodes();
        nodes.extend([
            json!({
                "id": "authored.component.animation", "parentId": "button-component",
                "orderKey": "z0", "kind": "animation_tree", "type": "animation_tree",
                "data": { "kind": "animation_tree" }
            }),
            json!({
                "id": "generated.nuxieComponentPress.button-component",
                "parentId": "authored.component.animation", "orderKey": "z1",
                "kind": "state_machine", "type": "state_machine",
                "data": { "kind": "state_machine", "inputs": [], "listeners": [] }
            }),
            json!({
                "id": "authored.component.layer", "parentId": "generated.nuxieComponentPress.button-component",
                "orderKey": "z2", "kind": "state_machine_layer", "type": "state_machine_layer",
                "data": { "kind": "state_machine_layer" }
            }),
            json!({
                "id": "authored.component.entry", "parentId": "authored.component.layer",
                "orderKey": "z3", "kind": "layer_state", "type": "layer_state",
                "data": { "kind": "layer_state", "type": "entry" }
            }),
        ]);

        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());

        assert!(lowered.animation_diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "animation.component_press.identity_collision"
                && diagnostic.node_id == "button-component"
        }));
    }

    /// Listeners written on a list's body become the first machine of the
    /// list's generated item artboard, which Rive's list plays per item.
    #[test]
    fn a_list_bodys_listeners_lower_onto_its_item_artboard() {
        let mut fixture: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/projection-corpus.json"
        ))
        .expect("projection corpus fixture parses");
        let nodes = fixture["document"]["nodes"]
            .as_array_mut()
            .expect("projection corpus nodes");
        let products = nodes
            .iter_mut()
            .find(|node| node["id"] == "products")
            .expect("projection list row");
        products["data"]["view"]["body"]["nodes"][0]["listeners"] = json!([{
            "id": "item.click",
            "targetObjectKey": "product-card",
            "listenerType": "click",
            "actions": [],
        }]);
        let lowered = lower_document(&source(nodes), &DocumentEnvironment::default());
        assert!(
            lowered.animation_diagnostics.is_empty(),
            "{:?}",
            lowered.animation_diagnostics
        );
        let tree = lowered
            .animation_trees
            .iter()
            .find(|tree| tree.artboard_id.as_deref() == Some("nuxie_list_item_products"))
            .expect("the item artboard has a tree");
        let machine = &tree.state_machines[0];
        assert_eq!(
            machine.name.as_deref(),
            Some("Generated List Item Handlers")
        );
        assert!(machine.instantiate_on_nested_occurrence);
        assert_eq!(machine.listeners.len(), 1);
        assert!(matches!(
            &machine.listeners[0].target,
            SceneAnimationTarget::View { node_id, .. } if node_id == "product-card"
        ));
    }

    /// A list body's listener for an event fired inside the item's
    /// component is named against the component's machines, as an
    /// authored machine's is: one naming an event nobody declares is an
    /// error, not a listener that never hears anything.
    #[test]
    fn a_list_bodys_listener_for_an_undeclared_nested_event_is_an_error() {
        let mut fixture: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/projection-corpus.json"
        ))
        .expect("projection corpus fixture parses");
        let nodes = fixture["document"]["nodes"]
            .as_array_mut()
            .expect("projection corpus nodes");
        let products = nodes
            .iter_mut()
            .find(|node| node["id"] == "products")
            .expect("projection list row");
        products["data"]["view"]["body"]["nodes"][0]["listeners"] = json!([{
            "id": "item.select",
            "targetObjectKey": "product-card",
            "listenerType": "event",
            "eventId": "card::event::select",
            "sourceArtboardId": "card",
            "actions": [],
        }]);
        let lowered = lower_document(&source(nodes), &DocumentEnvironment::default());
        assert!(
            lowered.animation_diagnostics.iter().any(|d| {
                d.code == "animation.schema.invalid_reference"
                    && d.message
                        .contains("which no machine of artboard 'card' declares")
            }),
            "{:?}",
            lowered.animation_diagnostics
        );
    }

    /// Native item playback must execute handlers and Pressable visual layers
    /// in the same machine.
    #[test]
    fn list_item_handlers_join_the_item_playback_machine() {
        let mut fixture: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/projection-corpus.json"
        ))
        .expect("projection corpus fixture parses");
        let nodes = fixture["document"]["nodes"]
            .as_array_mut()
            .expect("projection corpus nodes");
        let products = nodes
            .iter_mut()
            .find(|node| node["id"] == "products")
            .expect("projection list row");
        let card = &mut products["data"]["view"]["body"]["nodes"][0];
        card["systemId"] = json!("Pressable");
        card["props"]["pressableId"] = json!("pressable/product-card");
        card["props"]["hoverStyle"] = json!({ "backgroundColor": "#445566" });
        card["listeners"] = json!([{
            "id": "item.click",
            "targetObjectKey": "product-card",
            "listenerType": "click",
            "actions": [],
        }]);
        let lowered = lower_document(&source(nodes), &DocumentEnvironment::default());
        assert!(lowered.animation_diagnostics.is_empty(), "{:?}",lowered.animation_diagnostics);
        let tree = lowered.animation_trees.iter().find(|tree|tree.artboard_id.as_deref() == Some("nuxie_list_item_products")).unwrap();
        assert_eq!(tree.state_machines.len(),1);
        assert!(tree.state_machines[0].listeners.iter().any(|listener|listener.listener_id == "item.click"));
        assert!(!tree.linear_animations.is_empty());
        assert!(tree.state_machines[0].layers.iter().any(|layer|!layer.transitions.is_empty()));
    }

    #[test]
    fn list_item_handlers_and_visuals_join_selected_authored_machine() {
        for explicit_default in [false,true] {
            let mut fixture: Value = serde_json::from_str(include_str!(
                "../tests/fixtures/projection-corpus.json")).unwrap();
            let nodes = fixture["document"]["nodes"].as_array_mut().unwrap();
            let products = nodes.iter_mut().find(|node|node["id"] == "products").unwrap();
            if explicit_default { products["data"]["defaultStateMachineId"] = json!("item-second"); }
            let card = &mut products["data"]["view"]["body"]["nodes"][0];
            card["systemId"] = json!("Pressable");
            card["props"]["pressableId"] = json!("pressable/product-card");
            card["props"]["hoverStyle"] = json!({"backgroundColor":"#445566"});
            let selected = if explicit_default {"item-second"} else {"item-first"};
            card["listeners"] = json!([{"id":"item.click","targetObjectKey":"product-card","listenerType":"click",
                "actions":[{"id":"item.click.action","type":"triggerChange","inputId":format!("{selected}.trigger")}]}]);
            nodes.push(json!({"id":"products::animation_tree","parentId":"products","kind":"animation_tree","data":{}}));
            for (id,order) in [("item-first","a0"),("item-second","a1")] {
                nodes.push(json!({"id":id,"parentId":"products::animation_tree","orderKey":order,"kind":"state_machine",
                    "data":{"inputs":[{"id":format!("{id}.trigger"),"name":"pressable/product-card hovered","type":"trigger"}]}}));
                nodes.push(json!({"id":format!("{id}.layer"),"parentId":id,"kind":"state_machine_layer","data":{}}));
                for state in ["entry","any","exit"] {
                    nodes.push(json!({"id":format!("{id}.{state}"),"parentId":format!("{id}.layer"),"kind":"layer_state","data":{"type":state}}));
                }
            }
            let lowered = lower_document(&source(nodes), &DocumentEnvironment::default());
            assert!(lowered.animation_diagnostics.is_empty(), "{:?}",lowered.animation_diagnostics);
            let tree = lowered.animation_trees.iter().find(|tree|tree.artboard_id.as_deref() == Some("nuxie_list_item_products")).unwrap();
            assert_eq!(tree.state_machines.len(),2,"generated machines compose; authored choices survive");
            let active = tree.state_machines.iter().find(|machine|machine.node_id == selected).unwrap();
            assert!(active.listeners.iter().any(|listener|listener.listener_id == "item.click"));
            let names = active.inputs.iter().map(|input|match input {
                SceneStateMachineInput::Number {name,..} | SceneStateMachineInput::Boolean {name,..}
                    | SceneStateMachineInput::Trigger {name,..} => name,
            }).collect::<HashSet<_>>();
            assert_eq!(names.len(),active.inputs.len(),"composition preserves unique native input names");
            assert!(active.layers.len()>1,"generated press visuals execute alongside authored layer");
            assert!(!lowered.generated_property_owners.is_empty());
            for owner in &lowered.generated_property_owners {
                assert_eq!(owner.machine_id, selected);
                assert_eq!(owner.artboard_id, "nuxie_list_item_products");
                assert_eq!(owner.authored_host_node_id, "products");
                assert!(owner.layer_order > 0);
                assert_eq!(active.layers[owner.layer_order].node_id, owner.layer_id);
                let animation = tree.linear_animations.iter().find(|animation| animation.node_id == owner.animation_id).unwrap();
                assert!(animation.tracks.iter().any(|track| track.target == owner.target
                    && track.properties.iter().any(|property| property.property == owner.property)));
            }
            let other = tree.state_machines.iter().find(|machine|machine.node_id != selected).unwrap();
            assert!(other.listeners.is_empty());
            assert_eq!(other.layers.len(),1);
            assert_eq!(other.inputs.len(),1);
        }
    }

    #[test]
    fn nested_native_input_listeners_require_a_root_dispatch_machine() {
        for kind in ["keyboard", "textInput"] {
            let mut nodes = nested_pointer_dispatch_nodes();
            nodes.iter_mut().find(|node| node["id"] == "button-fill").unwrap()
                ["data"]["view"]["systemId"] = json!("TextInput");
            let listener = &mut nodes.iter_mut().find(|node| node["id"] == "button-interaction").unwrap()
                ["data"]["listeners"][0];
            listener["listenerType"] = json!(kind);
            listener["targetObjectKey"] = json!("view_input/button-fill");
            let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());
            assert!(lowered.animation_diagnostics.is_empty(), "{:?}", lowered.animation_diagnostics);
            let root = lowered.animation_trees.iter().find(|tree| tree.artboard_id.as_deref() == Some("screen"))
                .expect("native nested input needs a root dispatch player");
            assert_eq!(root.state_machines.len(), 1);
            assert_eq!(root.state_machines[0].node_id, "generated.nuxieNestedDispatch.screen");
        }
    }

    #[test]
    fn nested_pointer_occurrence_synthesizes_a_minimal_root_dispatch_machine() {
        let nodes = nested_pointer_dispatch_nodes();
        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());

        assert!(
            lowered.animation_diagnostics.is_empty(),
            "{:?}",
            lowered.animation_diagnostics
        );
        let screen_tree = lowered
            .animation_trees
            .iter()
            .find(|tree| tree.artboard_id.as_deref() == Some("screen"))
            .expect("interactive screen dispatch tree");
        assert_eq!(screen_tree.linear_animations.len(), 0);
        assert_eq!(screen_tree.events.len(), 0);
        assert_eq!(screen_tree.data_binds.len(), 0);
        assert_eq!(screen_tree.state_machines.len(), 1);
        let machine = &screen_tree.state_machines[0];
        assert_eq!(machine.node_id, "generated.nuxieNestedDispatch.screen");
        assert_eq!(
            machine.name.as_deref(),
            Some("Generated Nuxie Nested Dispatch")
        );
        assert!(machine.inputs.is_empty());
        assert!(machine.listeners.is_empty());
        assert_eq!(machine.layers.len(), 1);
        assert_eq!(machine.layers[0].states.len(), 3);
        assert!(machine.layers[0].transitions.is_empty());
    }

    #[test]
    fn compatibility_animation_projection_retains_nested_dispatch_synthesis() {
        let nodes = nested_pointer_dispatch_nodes();
        let lowered = lower_document_for_compatibility_animation_projection(
            &source(&nodes),
            &DocumentEnvironment::default(),
        );

        assert!(
            lowered.animation_diagnostics.is_empty(),
            "{:?}",
            lowered.animation_diagnostics
        );
        let screen_tree = lowered
            .animation_trees
            .iter()
            .find(|tree| tree.artboard_id.as_deref() == Some("screen"))
            .expect("compatibility projection dispatch tree");
        assert_eq!(screen_tree.state_machines.len(), 1);
        assert_eq!(
            screen_tree.state_machines[0].name.as_deref(),
            Some(GENERATED_NESTED_DISPATCH_MACHINE_NAME)
        );
    }

    #[test]
    fn nested_dispatch_synthesis_follows_transitive_component_instances() {
        let mut nodes = nested_pointer_dispatch_nodes();
        let screen_instance = nodes
            .iter_mut()
            .find(|node| node["id"] == "button-instance")
            .expect("screen component instance");
        screen_instance["data"]["componentArtboardId"] = json!("wrapper-component");
        nodes.extend([
            json!({ "id": "wrapper-component", "parentId": "root", "orderKey": "d", "kind": "artboard", "type": "artboard", "data": { "kind": "artboard", "isComponent": true, "canvas": { "dimensions": { "width": 200, "height": 56 } } } }),
            json!({ "id": "wrapper-component::view_tree", "parentId": "wrapper-component", "orderKey": "e", "kind": "view_tree", "type": "view_tree", "data": { "kind": "view_tree" } }),
            json!({
                "id": "wrapped-button-instance",
                "parentId": "wrapper-component::view_tree",
                "orderKey": "f",
                "kind": "view",
                "type": "view",
                "data": {
                    "kind": "view",
                    "viewKind": "component",
                    "componentArtboardId": "button-component",
                    "childVmRefPath": "vm.button",
                    "dataBindings": [],
                    "inputBindings": [],
                    "initialOverrides": [],
                    "view": {
                        "id": "wrapped-button-instance",
                        "type": "View",
                        "systemId": "ButtonComponent",
                        "props": { "style": { "width": 200, "height": 56 } }
                    }
                }
            }),
        ]);

        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());

        assert!(
            lowered.animation_diagnostics.is_empty(),
            "{:?}",
            lowered.animation_diagnostics
        );
        let screen_tree = lowered
            .animation_trees
            .iter()
            .find(|tree| tree.artboard_id.as_deref() == Some("screen"))
            .expect("transitively interactive screen dispatch tree");
        assert_eq!(screen_tree.state_machines.len(), 1);
        assert_eq!(
            screen_tree.state_machines[0].name.as_deref(),
            Some(GENERATED_NESTED_DISPATCH_MACHINE_NAME)
        );
    }

    #[test]
    fn nested_dispatch_synthesis_leaves_static_screens_without_animation_records() {
        let mut nodes = base_nodes();
        nodes[3]["data"]
            .as_object_mut()
            .expect("view data")
            .remove("controlAction");
        let lowered = lower_document(&source(&nodes[..4]), &DocumentEnvironment::default());

        assert!(lowered.animation_diagnostics.is_empty());
        assert!(lowered.animation_trees.is_empty());
    }

    #[test]
    fn nested_dispatch_synthesis_reuses_an_existing_root_machine() {
        let mut nodes = nested_pointer_dispatch_nodes();
        nodes.extend([
            json!({ "id": "screen::animation_tree", "parentId": "screen", "orderKey": "d", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "screen-machine", "parentId": "screen::animation_tree", "orderKey": "e", "kind": "state_machine", "type": "state_machine", "name": "Authored Root", "data": { "kind": "state_machine", "inputs": [], "listeners": [] } }),
            json!({ "id": "screen-layer", "parentId": "screen-machine", "orderKey": "f", "kind": "state_machine_layer", "type": "state_machine_layer", "data": { "kind": "state_machine_layer" } }),
            json!({ "id": "screen-entry", "parentId": "screen-layer", "orderKey": "g", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "entry" } }),
            json!({ "id": "screen-any", "parentId": "screen-layer", "orderKey": "h", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "any" } }),
            json!({ "id": "screen-exit", "parentId": "screen-layer", "orderKey": "i", "kind": "layer_state", "type": "layer_state", "data": { "kind": "layer_state", "type": "exit" } }),
        ]);
        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());

        assert!(
            lowered.animation_diagnostics.is_empty(),
            "{:?}",
            lowered.animation_diagnostics
        );
        let screen_tree = lowered
            .animation_trees
            .iter()
            .find(|tree| tree.artboard_id.as_deref() == Some("screen"))
            .expect("authored screen tree");
        assert_eq!(screen_tree.state_machines.len(), 1);
        assert_eq!(screen_tree.state_machines[0].node_id, "screen-machine");
    }

    #[test]
    fn nested_dispatch_synthesis_composes_root_linear_animation_playback() {
        let mut nodes = nested_pointer_dispatch_nodes();
        nodes.extend([
            json!({ "id": "screen::animation_tree", "parentId": "screen", "orderKey": "d", "kind": "animation_tree", "type": "animation_tree", "data": { "kind": "animation_tree" } }),
            json!({ "id": "screen-animation", "parentId": "screen::animation_tree", "orderKey": "e", "kind": "linear_animation", "type": "linear_animation", "name": "Authored Root Animation", "data": { "kind": "linear_animation", "fps": 60, "duration": 60, "speed": 1, "loopValue": 0 } }),
        ]);

        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());

        assert!(lowered.animation_diagnostics.is_empty(), "{:?}", lowered.animation_diagnostics);
        let screen_tree = lowered
            .animation_trees
            .iter()
            .find(|tree| tree.artboard_id.as_deref() == Some("screen"))
            .expect("authored screen animation tree");
        assert_eq!(screen_tree.linear_animations.len(), 1);
        assert_eq!(screen_tree.linear_animations[0].node_id, "screen-animation");
        assert_eq!(screen_tree.state_machines.len(), 1);
        assert!(screen_tree.state_machines[0].layers[0].states.iter().any(|state|
            matches!(state, SceneLayerState::Animation { animation_id, .. } if animation_id == "screen-animation")));
    }

    #[test]
    fn input_and_nested_component_share_root_timeline_dispatch() {
        let mut nodes = nested_pointer_dispatch_nodes();
        nodes.extend([
            json!({"id":"screen::animation_tree", "parentId":"screen", "orderKey":"x", "kind":"animation_tree", "type":"animation_tree", "data":{"kind":"animation_tree"}}),
            json!({"id":"screen-animation", "parentId":"screen::animation_tree", "orderKey":"y", "kind":"linear_animation", "type":"linear_animation", "data":{"kind":"linear_animation", "fps":60, "duration":60}}),
            json!({"id":"screen-input", "parentId":"screen::view_tree", "orderKey":"z", "kind":"view", "type":"view", "data":{"kind":"view", "view":{"id":"screen-input", "type":"View", "systemId":"TextInput", "props":{"value":"Hello"}}}}),
        ]);
        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());
        assert_eq!(lowered.animation_diagnostics.iter().filter(|diagnostic|
            diagnostic.code == "animation.nested_dispatch.linear_animation_conflict"
                && diagnostic.node_id == "screen").count(), 0);
        let tree = lowered.animation_trees.iter().find(|tree|
            tree.artboard_id.as_deref() == Some("screen")).unwrap();
        assert_eq!(tree.linear_animations[0].node_id, "screen-animation");
        assert_eq!(tree.state_machines.len(), 1);
    }

    #[test]
    fn nested_dispatch_synthesis_fails_closed_on_generated_identity_collision() {
        let mut nodes = nested_pointer_dispatch_nodes();
        nodes
            .iter_mut()
            .find(|node| node["id"] == "button-interaction")
            .expect("nested interaction machine")["id"] =
            json!("generated.nuxieNestedDispatch.screen");
        nodes
            .iter_mut()
            .find(|node| node["id"] == "button-layer")
            .expect("nested interaction layer")["parentId"] =
            json!("generated.nuxieNestedDispatch.screen");
        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());

        assert!(
            lowered.animation_diagnostics.iter().any(|diagnostic| {
                diagnostic.severity == "error"
                    && diagnostic.code == "animation.nested_dispatch.identity_collision"
                    && diagnostic.node_id == "screen"
            }),
            "diagnostics={:?}, trees={:?}, views={:?}",
            lowered.animation_diagnostics,
            lowered.animation_trees,
            lowered
                .scene_views
                .iter()
                .map(|view| (
                    &view.node_id,
                    &view.artboard_id,
                    &view.component_artboard_id
                ))
                .collect::<Vec<_>>()
        );
        assert!(lowered
            .animation_trees
            .iter()
            .all(|tree| tree.artboard_id.as_deref() != Some("screen")));
    }

    #[test]
    fn pressable_hover_style_lowers_to_native_boolean_machine() {
        let mut nodes = base_nodes();
        nodes[3] = json!({
            "id": "cta",
            "parentId": "screen::view_tree",
            "orderKey": "3",
            "kind": "view",
            "type": "view",
            "data": {
                "kind": "view",
                "view": {
                    "id": "cta",
                    "systemId": "Pressable",
                    "props": {
                        "pressableId": "cta",
                        "style": {
                            "backgroundColor": "#111827",
                            "opacity": 0.75
                        },
                        "hoverStyle": {
                            "backgroundColor": "#334155"
                        }
                    }
                }
            }
        });

        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());
        assert!(
            lowered.animation_diagnostics.is_empty(),
            "diagnostics={:?}, views={:?}",
            lowered.animation_diagnostics,
            lowered
                .scene_views
                .iter()
                .map(|view| (
                    &view.node_id,
                    &view.runtime_parent_node_id,
                    &view.component_type
                ))
                .collect::<Vec<_>>()
        );
        let tree = lowered
            .animation_trees
            .iter()
            .find(|tree| tree.artboard_id.as_deref() == Some("screen"))
            .expect("pressable visual tree");
        let machine = tree
            .state_machines
            .iter()
            .find(|machine| machine.name.as_deref() == Some("Generated Nuxie Pressable Visual"))
            .expect("pressable visual machine");

        assert!(machine.instantiate_on_nested_occurrence);
        assert!(machine.inputs.iter().any(|input| matches!(
            input,
            SceneStateMachineInput::Boolean {
                name,
                default_value: false,
                ..
            } if name == "cta hovered"
        )));
        assert_eq!(
            machine
                .listeners
                .iter()
                .map(|listener| listener.listener_type.clone())
                .collect::<Vec<_>>(),
            vec![
                SceneMachineListenerType::Enter,
                SceneMachineListenerType::Exit
            ],
        );

        let hover = tree
            .linear_animations
            .iter()
            .find(|animation| animation.name.as_deref() == Some("cta hover"))
            .expect("hover animation");
        let color = hover
            .tracks
            .iter()
            .find(|track| {
                track.target
                    == SceneAnimationTarget::View {
                        node_id: "cta".to_string(),
                        role: SceneAnimationTargetRole::FillColor,
                    }
            })
            .and_then(|track| track.properties.first())
            .and_then(|property| property.key_frames.first())
            .expect("hover background key");
        assert_eq!(color.value, json!(0xff33_4155_u32));

        let base = tree
            .linear_animations
            .iter()
            .find(|animation| animation.name.as_deref() == Some("cta base"))
            .expect("base animation");
        assert!(base.tracks.iter().any(|track| {
            track.target
                == SceneAnimationTarget::View {
                    node_id: "cta".to_string(),
                    role: SceneAnimationTargetRole::FillColor,
                }
                && track.properties.iter().any(|property| {
                    property.property == SceneAnimationProperty::Color
                        && property.key_frames[0].value == json!(0xff11_1827_u32)
                })
        }));
    }

    #[test]
    fn pressable_visual_combinations_preserve_overlay_precedence_and_partial_styles() {
        let mut nodes = base_nodes();
        nodes[3] = json!({
            "id": "cta",
            "parentId": "screen::view_tree",
            "orderKey": "3",
            "kind": "view",
            "type": "view",
            "data": {
                "kind": "view",
                "view": {
                    "id": "cta",
                    "systemId": "Pressable",
                    "props": {
                        "pressableId": "cta",
                        "selected": true,
                        "style": {
                            "backgroundColor": "#111827",
                            "borderColor": "#475569",
                            "borderWidth": 2,
                            "opacity": 0.9
                        },
                        "selectedStyle": { "backgroundColor": "#1e293b" },
                        "focusedStyle": { "opacity": 0.8 },
                        "hoverStyle": {
                            "backgroundColor": "#334155",
                            "color": "#f8fafc"
                        },
                        "pressedStyle": {
                            "backgroundColor": "#0f172a",
                            "borderColor": "#38bdf8"
                        }
                    }
                }
            }
        });
        nodes.push(json!({
            "id": "cta-label",
            "parentId": "cta",
            "orderKey": "3.1",
            "kind": "view",
            "type": "view",
            "data": {
                "kind": "view",
                "view": {
                    "id": "cta-label",
                    "systemId": "Text",
                    "props": {
                        "children": "Continue",
                        "style": { "color": "#cbd5e1" }
                    }
                }
            }
        }));

        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());
        assert!(
            lowered.animation_diagnostics.is_empty(),
            "diagnostics={:?}, views={:?}",
            lowered.animation_diagnostics,
            lowered
                .scene_views
                .iter()
                .map(|view| (
                    &view.node_id,
                    &view.runtime_parent_node_id,
                    &view.component_type
                ))
                .collect::<Vec<_>>()
        );
        let tree = lowered
            .animation_trees
            .iter()
            .find(|tree| tree.artboard_id.as_deref() == Some("screen"))
            .expect("pressable visual tree");
        let machine = tree
            .state_machines
            .iter()
            .find(|machine| machine.name.as_deref() == Some("Generated Nuxie Pressable Visual"))
            .expect("pressable visual machine");
        assert_eq!(
            machine
                .inputs
                .iter()
                .map(|input| match input {
                    SceneStateMachineInput::Boolean { name, .. } => name.as_str(),
                    _ => panic!("Pressable visual input must be boolean"),
                })
                .collect::<Vec<_>>(),
            vec!["cta focused", "cta hovered", "cta pressed"],
        );
        assert_eq!(tree.linear_animations.len(), 1 + 8);
        assert_eq!(
            machine
                .listeners
                .iter()
                .map(|listener| listener.listener_type.clone())
                .collect::<Vec<_>>(),
            vec![
                SceneMachineListenerType::Enter,
                SceneMachineListenerType::Exit,
                SceneMachineListenerType::Down,
                SceneMachineListenerType::Up,
            ],
        );

        let structural_base = tree
            .linear_animations
            .iter()
            .find(|animation| animation.name.as_deref() == Some("cta base"))
            .expect("selected structural base animation");
        assert!(structural_base.tracks.iter().any(|track| {
            track.target
                == SceneAnimationTarget::View {
                    node_id: "cta".to_string(),
                    role: SceneAnimationTargetRole::FillColor,
                }
                && track.properties.iter().any(|property| {
                    property.property == SceneAnimationProperty::Color
                        && property.key_frames[0].value == json!(0xff1e_293b_u32)
                })
        }));

        let active = tree
            .linear_animations
            .iter()
            .find(|animation| animation.name.as_deref() == Some("cta focused hover pressed"))
            .expect("fully active combination");
        let value = |role: SceneAnimationTargetRole,
                     property: SceneAnimationProperty,
                     target_node_id: &str| {
            active
                .tracks
                .iter()
                .find(|track| {
                    track.target
                        == SceneAnimationTarget::View {
                            node_id: target_node_id.to_string(),
                            role,
                        }
                })
                .and_then(|track| {
                    track
                        .properties
                        .iter()
                        .find(|track| track.property == property)
                })
                .and_then(|property| property.key_frames.first())
                .map(|frame| frame.value.clone())
                .expect("active style value")
        };
        assert_eq!(
            value(
                SceneAnimationTargetRole::FillColor,
                SceneAnimationProperty::Color,
                "cta",
            ),
            json!(0xff0f_172a_u32),
        );
        assert_eq!(
            value(
                SceneAnimationTargetRole::StrokeColor,
                SceneAnimationProperty::Color,
                "cta",
            ),
            json!(0xff38_bdf8_u32),
        );
        assert_eq!(
            value(
                SceneAnimationTargetRole::TextFillColor,
                SceneAnimationProperty::Color,
                "cta-label",
            ),
            json!(0xfff8_fafc_u32),
        );
        let opacity = value(
            SceneAnimationTargetRole::Shape,
            SceneAnimationProperty::Opacity,
            "cta",
        )
        .as_f64()
        .expect("opacity number");
        assert!((opacity - 0.8).abs() < 1.0e-6);
    }

    #[test]
    fn disabled_pressable_bakes_highest_priority_style_without_pointer_listeners() {
        let mut nodes = base_nodes();
        nodes[3] = json!({
            "id": "cta",
            "parentId": "screen::view_tree",
            "orderKey": "3",
            "kind": "view",
            "type": "view",
            "data": {
                "kind": "view",
                "view": {
                    "id": "cta",
                    "systemId": "Pressable",
                    "props": {
                        "disabled": true,
                        "selected": true,
                        "style": { "backgroundColor": "#111827" },
                        "selectedStyle": { "backgroundColor": "#1e293b" },
                        "hoverStyle": { "backgroundColor": "#334155" },
                        "pressedStyle": { "backgroundColor": "#0f172a" },
                        "disabledStyle": { "backgroundColor": "#64748b" }
                    }
                }
            }
        });

        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());
        assert!(lowered.animation_diagnostics.is_empty());
        let tree = lowered
            .animation_trees
            .iter()
            .find(|tree| tree.artboard_id.as_deref() == Some("screen"))
            .expect("pressable visual tree");
        let machine = tree
            .state_machines
            .iter()
            .find(|machine| machine.name.as_deref() == Some("Generated Nuxie Pressable Visual"))
            .expect("pressable visual machine");
        assert!(machine.inputs.is_empty());
        assert!(machine.listeners.is_empty());
        let animation = tree
            .linear_animations
            .iter()
            .find(|animation| animation.name.as_deref() == Some("cta base"))
            .expect("static disabled animation");
        assert_eq!(
            animation.tracks[0].properties[0].key_frames[0].value,
            json!(0xff64_748b_u32)
        );
    }

    #[test]
    fn embedded_list_pressable_lowers_on_the_generated_item_artboard() {
        let mut fixture: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/projection-corpus.json"
        ))
        .expect("projection corpus fixture parses");
        let nodes = fixture["document"]["nodes"]
            .as_array_mut()
            .expect("projection corpus nodes");
        let products = nodes
            .iter_mut()
            .find(|node| node["id"] == "products")
            .expect("projection list row");
        let product_card = &mut products["data"]["view"]["body"]["nodes"][0];
        product_card["systemId"] = json!("Pressable");
        product_card["props"]["pressableId"] = json!("pressable/product-card");
        product_card["props"]["style"]["backgroundColor"] = json!("#112233");
        product_card["props"]["hoverStyle"] = json!({
            "backgroundColor": "#445566"
        });
        product_card["props"]["pressedStyle"] = json!({
            "backgroundColor": "#778899"
        });

        let lowered = lower_document(&source(nodes), &DocumentEnvironment::default());
        assert!(
            lowered.animation_diagnostics.is_empty(),
            "{:?}",
            lowered.animation_diagnostics
        );
        let tree = lowered
            .animation_trees
            .iter()
            .find(|tree| tree.artboard_id.as_deref() == Some("nuxie_list_item_products"))
            .expect("list item artboard owns its Pressable visual machine");
        let machine = tree
            .state_machines
            .iter()
            .find(|machine| machine.name.as_deref() == Some("Generated Nuxie Pressable Visual"))
            .expect("embedded Pressable machine");
        assert!(machine.instantiate_on_nested_occurrence);
        assert_eq!(
            machine
                .listeners
                .iter()
                .map(|listener| (&listener.listener_type, &listener.target))
                .collect::<Vec<_>>(),
            vec![
                (
                    &SceneMachineListenerType::Enter,
                    &SceneAnimationTarget::View {
                        node_id: "product-card".to_string(),
                        role: SceneAnimationTargetRole::Shape,
                    },
                ),
                (
                    &SceneMachineListenerType::Exit,
                    &SceneAnimationTarget::View {
                        node_id: "product-card".to_string(),
                        role: SceneAnimationTargetRole::Shape,
                    },
                ),
                (
                    &SceneMachineListenerType::Down,
                    &SceneAnimationTarget::View {
                        node_id: "product-card".to_string(),
                        role: SceneAnimationTargetRole::Shape,
                    },
                ),
                (
                    &SceneMachineListenerType::Up,
                    &SceneAnimationTarget::View {
                        node_id: "product-card".to_string(),
                        role: SceneAnimationTargetRole::Shape,
                    },
                ),
            ],
        );
    }

    #[test]
    fn reachable_unsupported_pressable_style_fields_fail_loudly() {
        let mut nodes = base_nodes();
        nodes[3] = json!({
            "id": "cta",
            "parentId": "screen::view_tree",
            "orderKey": "3",
            "kind": "view",
            "type": "view",
            "data": {
                "kind": "view",
                "view": {
                    "id": "cta",
                    "systemId": "Pressable",
                    "props": {
                        "style": { "backgroundColor": "#111827" },
                        "hoverStyle": {
                            "transform": [{ "scale": 0.95 }]
                        }
                    }
                }
            }
        });

        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());
        assert!(lowered.animation_diagnostics.iter().any(|diagnostic| {
            diagnostic.severity == "error"
                && diagnostic.code == "animation.pressable.unsupported_state_style_field"
                && diagnostic.path.ends_with("hoverStyle.transform")
        }));
        assert!(lowered.animation_trees.iter().all(|tree| {
            tree.state_machines
                .iter()
                .all(|machine| machine.name.as_deref() != Some("Generated Nuxie Pressable Visual"))
        }));
    }

    fn push_project_interaction_action(
        nodes: &mut Vec<Value>,
        host_key: &str,
        trigger_type: &str,
        action: Value,
    ) {
        nodes.extend([
            json!({
                "id": "cta::interaction_tree", "parentId": host_key, "orderKey": "7",
                "kind": "interaction_tree", "type": "interaction_tree",
                "data": { "kind": "interaction_tree" }
            }),
            json!({
                "id": "interaction.cta.press", "parentId": "cta::interaction_tree", "orderKey": "8",
                "kind": "interaction", "type": "interaction",
                "data": {
                    "kind": "interaction", "enabled": true,
                    "trigger": { "type": trigger_type }
                }
            }),
            json!({
                "id": "interaction.action.cta", "parentId": "interaction.cta.press", "orderKey": "9",
                "kind": "interaction_action", "type": "interaction_action",
                "data": { "kind": "interaction_action", "action": action }
            }),
        ]);
    }

    #[test]
    fn generates_typed_pointer_machine_from_the_projectdo_interaction_family() {
        let mut nodes = base_nodes();
        push_project_interaction_action(
            &mut nodes,
            "cta",
            "press",
            json!({
                "type": "start_animation",
                "animationId": "animation.fade",
                "direction": "reverse",
                "restart": false
            }),
        );
        let source = source(&nodes);
        let mut lowered = lower_document_animations(&source);

        append_generated_journey_animation_machines(&source, &mut lowered);

        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let machine = &lowered.animation_trees[0].state_machines[0];
        assert_eq!(
            machine.node_id,
            "generated.startAnimation.interaction.cta.press.interaction.action.cta"
        );
        assert!(matches!(
            machine.listeners.as_slice(),
            [SceneStateMachineListener {
                target: SceneAnimationTarget::View { node_id, role: SceneAnimationTargetRole::Shape },
                listener_type: SceneMachineListenerType::Click,
                ..
            }] if node_id == "cta"
        ));
        assert!(matches!(
            &machine.layers[0].states[3],
            SceneLayerState::Animation { animation_id, speed, base }
                if animation_id == "animation.fade" && *speed == -1.0 && !base.reset
        ));
        assert_eq!(
            lowered.authored_press_targets,
            vec![SceneAuthoredPressTarget {
                artboard_id: "screen".into(),
                target_node_id: "cta".into(),
                authored_host_node_id: "cta".into(),
            }],
        );
    }

    #[test]
    fn generates_react_parity_event_from_the_projectdo_interaction_family() {
        let mut nodes = base_nodes();
        nodes
            .iter_mut()
            .find(|node| node["id"] == "cta")
            .expect("cta fixture")["data"]["view"]["instanceId"] = json!("instance.cta");
        push_project_interaction_action(
            &mut nodes,
            "cta",
            "press",
            json!({ "type": "send_event", "eventName": "continue_tapped" }),
        );
        let source = source(&nodes);
        let mut lowered = lower_document_animations(&source);

        append_generated_journey_animation_machines(&source, &mut lowered);

        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        let tree = &lowered.animation_trees[0];
        assert_eq!(tree.events.len(), 1);
        assert_eq!(
            tree.events[0]
                .string_properties
                .iter()
                .map(|property| (property.name.as_str(), property.value.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("nuxieTrigger", "press"),
                ("actionId", "action.cta"),
                ("componentId", "cta"),
                ("instanceId", "instance.cta"),
            ],
        );
        assert!(matches!(
            tree.state_machines[0].listeners.as_slice(),
            [SceneStateMachineListener {
                target: SceneAnimationTarget::View { node_id, role: SceneAnimationTargetRole::Shape },
                listener_type: SceneMachineListenerType::Click,
                actions,
                ..
            }] if node_id == "cta" && matches!(
                actions.as_slice(),
                [SceneMachineListenerAction::FireEvent { event_id, .. }]
                    if event_id == "generated.nuxieInteraction.cta.press.event"
            )
        ));
        assert_eq!(
            lowered.authored_press_targets,
            vec![SceneAuthoredPressTarget {
                artboard_id: "screen".into(),
                target_node_id: "cta".into(),
                authored_host_node_id: "cta".into(),
            }],
        );
    }

    #[test]
    fn projectdo_drag_interaction_lowers_to_a_native_drag_host_event() {
        let mut nodes = base_nodes();
        push_project_interaction_action(
            &mut nodes,
            "cta",
            "drag",
            json!({ "type": "send_event", "eventName": "card_dragged" }),
        );

        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());

        assert!(
            lowered.animation_diagnostics.is_empty(),
            "{:?}",
            lowered.animation_diagnostics
        );
        let tree = lowered
            .animation_trees
            .iter()
            .find(|tree| tree.artboard_id.as_deref() == Some("screen"))
            .expect("screen animation tree");
        assert_eq!(
            tree.events[0]
                .string_properties
                .iter()
                .map(|property| (property.name.as_str(), property.value.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("nuxieTrigger", "drag"),
                ("actionId", "action.cta"),
                ("componentId", "cta"),
            ],
        );
        assert!(matches!(
            tree.state_machines
                .iter()
                .find(|machine| machine.name.as_deref() == Some("Generated Nuxie Interaction"))
                .expect("generated host-interaction machine")
                .listeners
                .as_slice(),
            [SceneStateMachineListener {
                target: SceneAnimationTarget::View { node_id, role: SceneAnimationTargetRole::Shape },
                listener_type: SceneMachineListenerType::Drag,
                actions,
                ..
            }] if node_id == "cta" && matches!(
                actions.as_slice(),
                [SceneMachineListenerAction::FireEvent { event_id, .. }]
                    if event_id == "generated.nuxieInteraction.cta.drag.event"
            )
        ));
        assert!(lowered.authored_press_targets.is_empty());
    }

    #[test]
    fn constrained_projectdo_drag_fails_closed_instead_of_dropping_gesture_semantics() {
        let mut nodes = base_nodes();
        push_project_interaction_action(
            &mut nodes,
            "cta",
            "drag",
            json!({ "type": "send_event", "eventName": "card_swiped" }),
        );
        nodes
            .iter_mut()
            .find(|node| node["id"] == "interaction.cta.press")
            .expect("drag interaction")["data"]["trigger"] = json!({
            "type": "drag",
            "direction": "left",
            "threshold": 24
        });

        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());

        assert!(lowered.animation_trees.iter().all(|tree| {
            tree.events.iter().all(|event| {
                event
                    .string_properties
                    .iter()
                    .all(|property| property.value != "drag")
            })
        }));
        assert!(lowered.animation_diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "animation.interaction.unsupported_drag_constraint"
                && diagnostic.node_id == "interaction.cta.press"
                && diagnostic.path == "$.document.nodes[interaction.cta.press].data.trigger"
                && diagnostic.message.contains("direction")
                && diagnostic.message.contains("threshold")
        }));
    }

    #[test]
    fn projectdo_long_press_fails_closed_with_a_duration_specific_diagnostic() {
        let mut nodes = base_nodes();
        push_project_interaction_action(
            &mut nodes,
            "cta",
            "long_press",
            json!({ "type": "send_event", "eventName": "secondary_long_pressed" }),
        );
        nodes
            .iter_mut()
            .find(|node| node["id"] == "interaction.cta.press")
            .expect("long-press interaction")["data"]["trigger"]["minMs"] = json!(700);

        let lowered = lower_document(&source(&nodes), &DocumentEnvironment::default());

        assert!(lowered.animation_trees.iter().all(|tree| {
            tree.events.iter().all(|event| {
                event
                    .string_properties
                    .iter()
                    .all(|property| property.value != "long_press")
            })
        }));
        assert!(lowered.animation_diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "animation.interaction.unsupported_long_press_duration"
                && diagnostic.node_id == "interaction.cta.press"
                && diagnostic.path == "$.document.nodes[interaction.cta.press].data.trigger"
                && diagnostic.message.contains("700 ms")
                && diagnostic.message.contains("duration")
        }));
    }

    #[test]
    fn published_purchase_components_instantiate_their_interaction_machine() {
        let snapshot: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/purchase-scope-snapshot.json"
        ))
        .expect("purchase fixture");
        let nodes = snapshot["document"]["nodes"]
            .as_array()
            .expect("document nodes");
        let lowered = lower_document(&source(nodes), &DocumentEnvironment::default());
        assert!(
            lowered.animation_diagnostics.is_empty(),
            "{:?}",
            lowered.animation_diagnostics
        );
        let component = lowered
            .animation_trees
            .iter()
            .find(|tree| tree.artboard_id.as_deref() == Some("plan"))
            .expect("Plan card animation tree");
        let interaction = component
            .state_machines
            .iter()
            .find(|machine| machine.name.as_deref() == Some("Generated Nuxie Interaction"))
            .expect("authored purchase interaction");
        assert!(
            interaction.instantiate_on_nested_occurrence,
            "each Plan card occurrence must listen for its own purchase button taps"
        );
    }

    #[test]
    fn repeated_projectdo_interactions_defer_concrete_instance_identity_to_runtime_context() {
        let mut nodes = base_nodes();
        nodes
            .iter_mut()
            .find(|node| node["id"] == "cta")
            .expect("cta fixture")["data"]["view"]["repeatPath"] = json!(["dynamic"]);
        push_project_interaction_action(
            &mut nodes,
            "cta",
            "press",
            json!({ "type": "send_event", "eventName": "continue_tapped" }),
        );
        let source = source(&nodes);
        let mut lowered = lower_document_animations(&source);

        append_generated_journey_animation_machines(&source, &mut lowered);

        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        assert_eq!(lowered.animation_trees[0].events.len(), 1);
        assert_eq!(
            lowered.animation_trees[0].events[0]
                .string_properties
                .iter()
                .map(|property| property.name.as_str())
                .collect::<Vec<_>>(),
            vec!["nuxieTrigger", "actionId", "componentId"],
            "the exact list occurrence is reported by the retained runtime instead of being baked into the artifact",
        );
    }
}
