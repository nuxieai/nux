//! The whole plan, table by table in the order the format gives, and the
//! rows of `tables.rs`: types, fields, rules, enum values, features, slots,
//! derives, actions, writes, externs, mutations, refreshes, reads and
//! prepared reads.

use super::{
    BytesError, MOST_ROWS, R, ROW_BYTES, TEXT_BYTES, TYPE_BYTES, TagTable, W, codes, flow, header, instr, known,
    read_code, read_id, read_rows, scene, value, write_code, write_id, write_rows,
};
use crate::limits::MAX_VALUE_SIZE;
use crate::tables::{
    ActionRow, AnsweredBy, DeriveRow, EnumValueRow, ExternRow, FeatureRow, FieldRow, MutationRow, PreparedRow, ReadRow,
    RefreshRow, RuleKind, RuleRow, SlotRow, Tables, TypeKind, WriteRow,
};

/// Every table and pool, in order.
pub(super) fn write_plan(w: &mut W, tables: &Tables, format_version: u16) -> Result<(), BytesError> {
    // A new table? Write it here and in the reader below, then see README.md in this folder.
    let Tables {
        header,
        types,
        fields,
        rules,
        enum_values,
        // Worked out when a plan loads, never written.
        word_order: _,
        features,
        slots,
        derives,
        actions,
        writes,
        components,
        props,
        component_slots,
        component_actions,
        bindings,
        regions,
        arms,
        object_arms,
        elements,
        element_objects,
        constants,
        binding_targets,
        site_constants,
        site_targets,
        exit_animations,
        exit_objects,
        exit_constants,
        exit_targets,
        faces,
        face_slots,
        follows,
        follow_parts,
        follow_constants,
        follow_targets,
        motions,
        motion_parts,
        motion_constants,
        motion_targets,
        motion_inputs,
        motion_triggers,
        arm_props,
        handed,
        inputs,
        engine_events,
        event_arguments,
        routes,
        route_props,
        router,
        stack_routes,
        path_params,
        detents,
        stack_props,
        swipe_controls,
        swipe_sides,
        islands,
        handlers,
        arguments,
        entries,
        exits,
        entry_wait_reads,
        goal,
        externs,
        mutations,
        refreshes,
        reads,
        prepared,
        resources,
        facts,
        tasks,
        hearings,
        assets,
        transitions,
        shared_elements,
        strings,
        code,
        data,
    } = tables;
    header::write_header(w, header, format_version);
    w.list("types", types, MOST_ROWS, write_type)?;
    w.list("fields", fields, MOST_ROWS, write_field)?;
    w.list("rules", rules, MOST_ROWS, write_rule)?;
    w.list("enum_values", enum_values, MOST_ROWS, write_enum_value)?;
    w.list("features", features, MOST_ROWS, write_feature)?;
    w.list("slots", slots, MOST_ROWS, write_slot)?;
    w.list("derives", derives, MOST_ROWS, write_derive)?;
    w.list("actions", actions, MOST_ROWS, write_action)?;
    w.list("writes", writes, MOST_ROWS, write_write)?;
    w.list("components", components, MOST_ROWS, flow::write_component)?;
    w.list("props", props, MOST_ROWS, flow::write_prop)?;
    w.list("component_slots", component_slots, MOST_ROWS, flow::write_own_slot)?;
    w.list("component_actions", component_actions, MOST_ROWS, flow::write_component_action)?;
    w.list("bindings", bindings, MOST_ROWS, flow::write_binding)?;
    w.list("regions", regions, MOST_ROWS, flow::write_region)?;
    w.list("arms", arms, MOST_ROWS, flow::write_arm)?;
    w.list("object_arms", object_arms, MOST_ROWS, flow::write_object_arm)?;
    w.list("elements", elements, MOST_ROWS, flow::write_element)?;
    w.list("element_objects", element_objects, MOST_ROWS, flow::write_element_object)?;
    w.list("constants", constants, MOST_ROWS, flow::write_constant)?;
    w.list("binding_targets", binding_targets, MOST_ROWS, flow::write_binding_target)?;
    w.list("site_constants", site_constants, MOST_ROWS, flow::write_site_constant)?;
    w.list("site_targets", site_targets, MOST_ROWS, flow::write_site_target)?;
    w.list("exit_animations", exit_animations, MOST_ROWS, flow::write_exit_animation)?;
    w.list("exit_objects", exit_objects, MOST_ROWS, flow::write_exit_object)?;
    w.list("exit_constants", exit_constants, MOST_ROWS, flow::write_constant)?;
    w.list("exit_targets", exit_targets, MOST_ROWS, flow::write_exit_target)?;
    w.list("faces", faces, MOST_ROWS, flow::write_face)?;
    w.list("face_slots", face_slots, MOST_ROWS, flow::write_face_slot)?;
    w.list("follows", follows, MOST_ROWS, flow::write_follow)?;
    w.list("follow_parts", follow_parts, MOST_ROWS, flow::write_follow_part)?;
    w.list("follow_constants", follow_constants, MOST_ROWS, flow::write_constant)?;
    w.list("follow_targets", follow_targets, MOST_ROWS, flow::write_follow_target)?;
    w.list("motions", motions, MOST_ROWS, flow::write_motion)?;
    w.list("motion_parts", motion_parts, MOST_ROWS, flow::write_motion_part)?;
    w.list("motion_constants", motion_constants, MOST_ROWS, flow::write_constant)?;
    w.list("motion_targets", motion_targets, MOST_ROWS, flow::write_motion_target)?;
    w.list("motion_inputs", motion_inputs, MOST_ROWS, flow::write_motion_input)?;
    w.list("motion_triggers", motion_triggers, MOST_ROWS, flow::write_motion_trigger)?;
    w.list("arm_props", arm_props, MOST_ROWS, flow::write_arm_prop)?;
    w.list("handed", handed, MOST_ROWS, flow::write_handed)?;
    w.list("inputs", inputs, MOST_ROWS, flow::write_input)?;
    w.list("engine_events", engine_events, MOST_ROWS, flow::write_engine_event)?;
    w.list("event_arguments", event_arguments, MOST_ROWS, flow::write_event_argument)?;
    w.list("routes", routes, MOST_ROWS, flow::write_route)?;
    w.list("route_props", route_props, MOST_ROWS, flow::write_route_prop)?;
    if let Some(router) = w.mark(router.as_ref()) {
        flow::write_router(w, router);
    }
    w.list("stack_routes", stack_routes, MOST_ROWS, flow::write_stack_route)?;
    w.list("path_params", path_params, MOST_ROWS, flow::write_path_param)?;
    w.list("detents", detents, MOST_ROWS, flow::write_detent_row)?;
    w.list("stack_props", stack_props, MOST_ROWS, flow::write_stack_prop)?;
    w.list("swipe_controls", swipe_controls, MOST_ROWS, flow::write_swipe_control)?;
    w.list("swipe_sides", swipe_sides, MOST_ROWS, flow::write_swipe_side)?;
    w.list("islands", islands, MOST_ROWS, |w, row| flow::write_island(w, row, format_version))?;
    w.list("handlers", handlers, MOST_ROWS, flow::write_handler)?;
    w.list("arguments", arguments, MOST_ROWS, flow::write_argument)?;
    w.list("entries", entries, MOST_ROWS, flow::write_entry)?;
    w.list("exits", exits, MOST_ROWS, flow::write_exit)?;
    w.list("entry_wait_reads", entry_wait_reads, MOST_ROWS, flow::write_entry_wait_read)?;
    if let Some(goal) = w.mark(goal.as_ref()) {
        flow::write_goal(w, goal);
    }
    w.list("externs", externs, MOST_ROWS, write_extern)?;
    w.list("mutations", mutations, MOST_ROWS, write_mutation)?;
    w.list("refreshes", refreshes, MOST_ROWS, write_refresh)?;
    w.list("reads", reads, MOST_ROWS, write_read)?;
    w.list("prepared", prepared, MOST_ROWS, write_prepared)?;
    w.list("resources", resources, MOST_ROWS, known::write_resource)?;
    w.list("facts", facts, MOST_ROWS, known::write_fact)?;
    w.list("tasks", tasks, MOST_ROWS, known::write_task)?;
    w.list("hearings", hearings, MOST_ROWS, scene::write_hearing)?;
    w.list("assets", assets, MOST_ROWS, scene::write_asset)?;
    w.list("transitions", transitions, MOST_ROWS, scene::write_transition)?;
    w.list("shared_elements", shared_elements, MOST_ROWS, scene::write_shared_element)?;
    w.list("strings", strings, MOST_ROWS, |w, text| w.text("string", text, MAX_VALUE_SIZE))?;
    w.list("code", code, MOST_ROWS, |w, each| {
        instr::write_instr(w, each);
        Ok(())
    })?;
    w.list("data", data, MOST_ROWS, value::write)
}

pub(super) fn read_plan(r: &mut R<'_>) -> Result<Tables, BytesError> {
    let (header, format_version) = header::read_header(r)?;
    let types = r.list("types", MOST_ROWS, TYPE_BYTES, read_type)?;
    let fields = r.list("fields", MOST_ROWS, ROW_BYTES, read_field)?;
    let rules = r.list("rules", MOST_ROWS, ROW_BYTES, read_rule)?;
    let enum_values = r.list("enum_values", MOST_ROWS, ROW_BYTES, read_enum_value)?;
    let features = r.list("features", MOST_ROWS, ROW_BYTES, read_feature)?;
    let slots = r.list("slots", MOST_ROWS, ROW_BYTES, read_slot)?;
    let derives = r.list("derives", MOST_ROWS, ROW_BYTES, read_derive)?;
    let actions = r.list("actions", MOST_ROWS, ROW_BYTES, read_action)?;
    let writes = r.list("writes", MOST_ROWS, ROW_BYTES, read_write)?;
    let components = r.list("components", MOST_ROWS, ROW_BYTES, flow::read_component)?;
    let props = r.list("props", MOST_ROWS, ROW_BYTES, flow::read_prop)?;
    let component_slots = r.list("component_slots", MOST_ROWS, ROW_BYTES, flow::read_own_slot)?;
    let component_actions = r.list("component_actions", MOST_ROWS, ROW_BYTES, flow::read_component_action)?;
    let bindings = r.list("bindings", MOST_ROWS, ROW_BYTES, flow::read_binding)?;
    let regions = r.list("regions", MOST_ROWS, ROW_BYTES, flow::read_region)?;
    let arms = r.list("arms", MOST_ROWS, ROW_BYTES, flow::read_arm)?;
    let object_arms = r.list("object_arms", MOST_ROWS, ROW_BYTES, flow::read_object_arm)?;
    let elements = r.list("elements", MOST_ROWS, ROW_BYTES, flow::read_element)?;
    let element_objects = r.list("element_objects", MOST_ROWS, ROW_BYTES, flow::read_element_object)?;
    let constants = r.list("constants", MOST_ROWS, ROW_BYTES, flow::read_constant)?;
    let binding_targets = r.list("binding_targets", MOST_ROWS, ROW_BYTES, flow::read_binding_target)?;
    let site_constants = r.list("site_constants", MOST_ROWS, ROW_BYTES, flow::read_site_constant)?;
    let site_targets = r.list("site_targets", MOST_ROWS, ROW_BYTES, flow::read_site_target)?;
    let exit_animations = r.list("exit_animations", MOST_ROWS, ROW_BYTES, flow::read_exit_animation)?;
    let exit_objects = r.list("exit_objects", MOST_ROWS, ROW_BYTES, flow::read_exit_object)?;
    let exit_constants = r.list("exit_constants", MOST_ROWS, ROW_BYTES, flow::read_constant)?;
    let exit_targets = r.list("exit_targets", MOST_ROWS, ROW_BYTES, flow::read_exit_target)?;
    let faces = r.list("faces", MOST_ROWS, ROW_BYTES, flow::read_face)?;
    let face_slots = r.list("face_slots", MOST_ROWS, ROW_BYTES, flow::read_face_slot)?;
    let follows = r.list("follows", MOST_ROWS, ROW_BYTES, flow::read_follow)?;
    let follow_parts = r.list("follow_parts", MOST_ROWS, ROW_BYTES, flow::read_follow_part)?;
    let follow_constants = r.list("follow_constants", MOST_ROWS, ROW_BYTES, flow::read_constant)?;
    let follow_targets = r.list("follow_targets", MOST_ROWS, ROW_BYTES, flow::read_follow_target)?;
    let motions = r.list("motions", MOST_ROWS, ROW_BYTES, flow::read_motion)?;
    let motion_parts = r.list("motion_parts", MOST_ROWS, ROW_BYTES, flow::read_motion_part)?;
    let motion_constants = r.list("motion_constants", MOST_ROWS, ROW_BYTES, flow::read_constant)?;
    let motion_targets = r.list("motion_targets", MOST_ROWS, ROW_BYTES, flow::read_motion_target)?;
    let motion_inputs = r.list("motion_inputs", MOST_ROWS, ROW_BYTES, flow::read_motion_input)?;
    let motion_triggers = r.list("motion_triggers", MOST_ROWS, ROW_BYTES, flow::read_motion_trigger)?;
    let arm_props = r.list("arm_props", MOST_ROWS, ROW_BYTES, flow::read_arm_prop)?;
    let handed = r.list("handed", MOST_ROWS, ROW_BYTES, flow::read_handed)?;
    let inputs = r.list("inputs", MOST_ROWS, ROW_BYTES, flow::read_input)?;
    let engine_events = r.list("engine_events", MOST_ROWS, ROW_BYTES, flow::read_engine_event)?;
    let event_arguments = r.list("event_arguments", MOST_ROWS, ROW_BYTES, flow::read_event_argument)?;
    let routes = r.list("routes", MOST_ROWS, ROW_BYTES, flow::read_route)?;
    let route_props = r.list("route_props", MOST_ROWS, ROW_BYTES, flow::read_route_prop)?;
    let router = r.optional(flow::read_router)?;
    let stack_routes = r.list("stack_routes", MOST_ROWS, ROW_BYTES, flow::read_stack_route)?;
    let path_params = r.list("path_params", MOST_ROWS, ROW_BYTES, flow::read_path_param)?;
    let detents = r.list("detents", MOST_ROWS, ROW_BYTES, flow::read_detent_row)?;
    let stack_props = r.list("stack_props", MOST_ROWS, ROW_BYTES, flow::read_stack_prop)?;
    let swipe_controls = r.list("swipe_controls", MOST_ROWS, ROW_BYTES, flow::read_swipe_control)?;
    let swipe_sides = r.list("swipe_sides", MOST_ROWS, ROW_BYTES, flow::read_swipe_side)?;
    let islands = r.list("islands", MOST_ROWS, ROW_BYTES, |r| flow::read_island(r, format_version))?;
    let handlers = r.list("handlers", MOST_ROWS, ROW_BYTES, flow::read_handler)?;
    let arguments = r.list("arguments", MOST_ROWS, ROW_BYTES, flow::read_argument)?;
    let entries = r.list("entries", MOST_ROWS, ROW_BYTES, flow::read_entry)?;
    let exits = r.list("exits", MOST_ROWS, ROW_BYTES, flow::read_exit)?;
    let entry_wait_reads = r.list("entry_wait_reads", MOST_ROWS, ROW_BYTES, flow::read_entry_wait_read)?;
    let goal = r.optional(flow::read_goal)?;
    let externs = r.list("externs", MOST_ROWS, ROW_BYTES, read_extern)?;
    let mutations = r.list("mutations", MOST_ROWS, ROW_BYTES, read_mutation)?;
    let refreshes = r.list("refreshes", MOST_ROWS, ROW_BYTES, read_refresh)?;
    let reads = r.list("reads", MOST_ROWS, ROW_BYTES, read_read)?;
    let prepared = r.list("prepared", MOST_ROWS, ROW_BYTES, read_prepared)?;
    let resources = r.list("resources", MOST_ROWS, ROW_BYTES, known::read_resource)?;
    let facts = r.list("facts", MOST_ROWS, ROW_BYTES, known::read_fact)?;
    let tasks = r.list("tasks", MOST_ROWS, ROW_BYTES, known::read_task)?;
    let hearings = r.list("hearings", MOST_ROWS, scene::HEARING_BYTES, scene::read_hearing)?;
    let assets = r.list("assets", MOST_ROWS, scene::ASSET_BYTES, scene::read_asset)?;
    let transitions = r.list("transitions", MOST_ROWS, scene::TRANSITION_BYTES, scene::read_transition)?;
    let shared_elements = r.list("shared_elements", MOST_ROWS, scene::SHARED_ELEMENT_BYTES, scene::read_shared_element)?;
    let strings = r.list("strings", MOST_ROWS, TEXT_BYTES, |r| r.text("string", MAX_VALUE_SIZE))?;
    let code = r.list("code", MOST_ROWS, instr::INSTR_BYTES, |r| instr::read_instr(r, format_version))?;
    let data = r.list("data", MOST_ROWS, value::VALUE_BYTES, value::read)?;
    Ok(Tables {
        header,
        types,
        fields,
        rules,
        enum_values,
        word_order: Vec::new(),
        features,
        slots,
        derives,
        actions,
        writes,
        components,
        props,
        component_slots,
        component_actions,
        bindings,
        regions,
        arms,
        object_arms,
        elements,
        element_objects,
        constants,
        binding_targets,
        site_constants,
        site_targets,
        exit_animations,
        exit_objects,
        exit_constants,
        exit_targets,
        faces,
        face_slots,
        follows,
        follow_parts,
        follow_constants,
        follow_targets,
        motions,
        motion_parts,
        motion_constants,
        motion_targets,
        motion_inputs,
        motion_triggers,
        arm_props,
        handed,
        inputs,
        engine_events,
        event_arguments,
        routes,
        route_props,
        router,
        stack_routes,
        path_params,
        detents,
        stack_props,
        swipe_controls,
        swipe_sides,
        islands,
        handlers,
        arguments,
        entries,
        exits,
        entry_wait_reads,
        goal,
        externs,
        mutations,
        refreshes,
        reads,
        prepared,
        resources,
        facts,
        tasks,
        hearings,
        assets,
        transitions,
        shared_elements,
        strings,
        code,
        data,
    })
}

/// A type: its case's number, then what the case carries.
fn write_type(w: &mut W, kind: &TypeKind) -> Result<(), BytesError> {
    use super::codes::type_kind as n;
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match kind {
        TypeKind::Number => w.u8(n::NUMBER),
        TypeKind::Boolean => w.u8(n::BOOLEAN),
        TypeKind::Text => w.u8(n::TEXT),
        TypeKind::Duration => w.u8(n::DURATION),
        TypeKind::Moment => w.u8(n::MOMENT),
        TypeKind::Enum { values } => {
            w.u8(n::ENUM);
            write_rows(w, *values);
        }
        TypeKind::Shape { fields, label } => {
            w.u8(n::SHAPE);
            write_rows(w, *fields);
            if let Some(label) = w.mark(*label) {
                write_id(w, label);
            }
        }
        TypeKind::List(item) => {
            w.u8(n::LIST);
            write_id(w, *item);
        }
        TypeKind::Optional(inner) => {
            w.u8(n::OPTIONAL);
            write_id(w, *inner);
        }
        TypeKind::Map { key, value } => {
            w.u8(n::MAP);
            write_id(w, *key);
            write_id(w, *value);
        }
    }
    Ok(())
}

fn read_type(r: &mut R<'_>) -> Result<TypeKind, BytesError> {
    use super::codes::type_kind as n;
    Ok(match r.u8()? {
        n::NUMBER => TypeKind::Number,
        n::BOOLEAN => TypeKind::Boolean,
        n::TEXT => TypeKind::Text,
        n::DURATION => TypeKind::Duration,
        n::MOMENT => TypeKind::Moment,
        n::ENUM => TypeKind::Enum { values: read_rows(r)? },
        n::SHAPE => TypeKind::Shape {
            fields: read_rows(r)?,
            label: r.optional(read_id)?,
        },
        n::LIST => TypeKind::List(read_id(r)?),
        n::OPTIONAL => TypeKind::Optional(read_id(r)?),
        n::MAP => {
            let key = read_id(r)?;
            let value = read_id(r)?;
            TypeKind::Map { key, value }
        }
        found => return Err(codes::unknown(TagTable::TypeKind, found)),
    })
}

fn write_rule(w: &mut W, row: &RuleRow) -> Result<(), BytesError> {
    use super::codes::rule_kind as n;
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let RuleRow { field, kind } = row;
    write_id(w, *field);
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match kind {
        RuleKind::Required => w.u8(n::REQUIRED),
        RuleKind::Format(format) => {
            w.u8(n::FORMAT);
            w.u8(codes::format(*format));
        }
        RuleKind::Least(number) => {
            w.u8(n::LEAST);
            w.float(*number);
        }
        RuleKind::Most(number) => {
            w.u8(n::MOST);
            w.float(*number);
        }
    }
    Ok(())
}

fn read_rule(r: &mut R<'_>) -> Result<RuleRow, BytesError> {
    use super::codes::rule_kind as n;
    let field = read_id(r)?;
    let kind = match r.u8()? {
        n::REQUIRED => RuleKind::Required,
        n::FORMAT => RuleKind::Format(codes::format_of(r.u8()?)?),
        n::LEAST => RuleKind::Least(r.float()?),
        n::MOST => RuleKind::Most(r.float()?),
        found => return Err(codes::unknown(TagTable::RuleKind, found)),
    };
    Ok(RuleRow { field, kind })
}

fn write_field(w: &mut W, row: &FieldRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let FieldRow { shape, name, ty, label } = row;
    write_id(w, *shape);
    write_id(w, *name);
    write_id(w, *ty);
    if let Some(label) = w.mark(*label) {
        write_id(w, label);
    }
    Ok(())
}

fn read_field(r: &mut R<'_>) -> Result<FieldRow, BytesError> {
    let shape = read_id(r)?;
    let name = read_id(r)?;
    let ty = read_id(r)?;
    let label = r.optional(read_id)?;
    Ok(FieldRow { shape, name, ty, label })
}

fn write_enum_value(w: &mut W, row: &EnumValueRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let EnumValueRow { of, name } = row;
    write_id(w, *of);
    write_id(w, *name);
    Ok(())
}

fn read_enum_value(r: &mut R<'_>) -> Result<EnumValueRow, BytesError> {
    let of = read_id(r)?;
    let name = read_id(r)?;
    Ok(EnumValueRow { of, name })
}

fn write_feature(w: &mut W, row: &FeatureRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let FeatureRow { name } = row;
    write_id(w, *name);
    Ok(())
}

fn read_feature(r: &mut R<'_>) -> Result<FeatureRow, BytesError> {
    let name = read_id(r)?;
    Ok(FeatureRow { name })
}

fn write_slot(w: &mut W, row: &SlotRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let SlotRow {
        name,
        ty,
        start,
        in_record,
        saved,
        persist,
    } = row;
    write_id(w, *name);
    write_id(w, *ty);
    write_code(w, *start);
    w.flag(*in_record);
    w.flag(*saved);
    w.flag(*persist);
    Ok(())
}

fn read_slot(r: &mut R<'_>) -> Result<SlotRow, BytesError> {
    let name = read_id(r)?;
    let ty = read_id(r)?;
    let start = read_code(r)?;
    let in_record = r.flag()?;
    let saved = r.flag()?;
    let persist = r.flag()?;
    Ok(SlotRow {
        name,
        ty,
        start,
        in_record,
        saved,
        persist,
    })
}

fn write_derive(w: &mut W, row: &DeriveRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let DeriveRow { name, ty, body, fact } = row;
    write_id(w, *name);
    write_id(w, *ty);
    write_code(w, *body);
    w.flag(*fact);
    Ok(())
}

fn read_derive(r: &mut R<'_>) -> Result<DeriveRow, BytesError> {
    let name = read_id(r)?;
    let ty = read_id(r)?;
    let body = read_code(r)?;
    let fact = r.flag()?;
    Ok(DeriveRow { name, ty, body, fact })
}

fn write_action(w: &mut W, row: &ActionRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ActionRow {
        name,
        params,
        writes,
        body,
        home,
    } = row;
    write_id(w, *name);
    write_id(w, *params);
    write_rows(w, *writes);
    write_code(w, *body);
    w.u8(codes::home(*home));
    Ok(())
}

fn read_action(r: &mut R<'_>) -> Result<ActionRow, BytesError> {
    let name = read_id(r)?;
    let params = read_id(r)?;
    let writes = read_rows(r)?;
    let body = read_code(r)?;
    let home = codes::home_of(r.u8()?)?;
    Ok(ActionRow {
        name,
        params,
        writes,
        body,
        home,
    })
}

fn write_write(w: &mut W, row: &WriteRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let WriteRow { action, slot } = row;
    write_id(w, *action);
    write_id(w, *slot);
    Ok(())
}

fn read_write(r: &mut R<'_>) -> Result<WriteRow, BytesError> {
    let action = read_id(r)?;
    let slot = read_id(r)?;
    Ok(WriteRow { action, slot })
}

fn write_extern(w: &mut W, row: &ExternRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ExternRow {
        name,
        params,
        place,
        answer,
        source,
        by,
    } = row;
    write_id(w, *name);
    write_id(w, *params);
    w.u8(codes::place(*place));
    if let Some(answer) = w.mark(*answer) {
        write_id(w, answer);
    }
    w.flag(*source);
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match by {
        AnsweredBy::App => w.u8(codes::answered_by::APP),
        AnsweredBy::Steps => w.u8(codes::answered_by::STEPS),
        AnsweredBy::Library(path) => {
            w.u8(codes::answered_by::LIBRARY);
            write_id(w, *path);
        }
    }
    Ok(())
}

fn read_extern(r: &mut R<'_>) -> Result<ExternRow, BytesError> {
    let name = read_id(r)?;
    let params = read_id(r)?;
    let place = codes::place_of(r.u8()?)?;
    let answer = r.optional(read_id)?;
    let source = r.flag()?;
    let by = match r.u8()? {
        codes::answered_by::APP => AnsweredBy::App,
        codes::answered_by::STEPS => AnsweredBy::Steps,
        codes::answered_by::LIBRARY => AnsweredBy::Library(read_id(r)?),
        found => return Err(codes::unknown(TagTable::AnsweredBy, found)),
    };
    Ok(ExternRow {
        name,
        params,
        place,
        answer,
        source,
        by,
    })
}

fn write_mutation(w: &mut W, row: &MutationRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let MutationRow {
        name,
        ty,
        mode,
        then,
        refreshes,
    } = row;
    write_id(w, *name);
    write_id(w, *ty);
    w.u8(codes::mode(*mode));
    if let Some(then) = w.mark(*then) {
        write_id(w, then);
    }
    write_rows(w, *refreshes);
    Ok(())
}

fn read_mutation(r: &mut R<'_>) -> Result<MutationRow, BytesError> {
    let name = read_id(r)?;
    let ty = read_id(r)?;
    let mode = codes::mode_of(r.u8()?)?;
    let then = r.optional(read_id)?;
    let refreshes = read_rows(r)?;
    Ok(MutationRow {
        name,
        ty,
        mode,
        then,
        refreshes,
    })
}

fn write_refresh(w: &mut W, row: &RefreshRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let RefreshRow { mutation, read } = row;
    write_id(w, *mutation);
    write_id(w, *read);
    Ok(())
}

fn read_refresh(r: &mut R<'_>) -> Result<RefreshRow, BytesError> {
    let mutation = read_id(r)?;
    let read = read_id(r)?;
    Ok(RefreshRow { mutation, read })
}

fn write_read(w: &mut W, row: &ReadRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ReadRow {
        name,
        source,
        arguments,
        when,
        position,
        transient,
        answer,
    } = row;
    write_id(w, *name);
    write_id(w, *source);
    write_code(w, *arguments);
    if let Some(when) = w.mark(*when) {
        write_code(w, when);
    }
    w.u32(*position);
    w.flag(*transient);
    if let Some(answer) = w.mark(*answer) {
        write_id(w, answer);
    }
    Ok(())
}

fn read_read(r: &mut R<'_>) -> Result<ReadRow, BytesError> {
    let name = read_id(r)?;
    let source = read_id(r)?;
    let arguments = read_code(r)?;
    let when = r.optional(read_code)?;
    let position = r.u32()?;
    let transient = r.flag()?;
    let answer = r.optional(read_id)?;
    Ok(ReadRow {
        name,
        source,
        arguments,
        when,
        position,
        transient,
        answer,
    })
}

fn write_prepared(w: &mut W, row: &PreparedRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let PreparedRow { read } = row;
    write_id(w, *read);
    Ok(())
}

fn read_prepared(r: &mut R<'_>) -> Result<PreparedRow, BytesError> {
    let read = read_id(r)?;
    Ok(PreparedRow { read })
}
