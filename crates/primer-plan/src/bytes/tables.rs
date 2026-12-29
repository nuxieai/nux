//! The whole plan, table by table in the order the format gives, and the
//! rows of `tables.rs`: types, fields, rules, enum values, features, slots,
//! derives, actions, writes, externs, mutations, refreshes, reads and
//! prepared reads.

use super::{
    BytesError, MOST_ROWS, R, ReadResult, TEXT_BYTES, TYPE_BYTES, TagTable, W, codes, flow, header, instr, known,
    read_code, read_id, read_opt_id, read_rows, scene, value, write_code, write_id, write_rows,
};
use crate::limits::MAX_VALUE_SIZE;
use crate::tables::{
    ActionRow, AnsweredBy, DeriveRow, EnumValueRow, ExternRow, FeatureRow, FieldRow, MutationRow, PreparedRow, ReadRetry, ReadRow,
    RefreshRow, RuleKind, RuleRow, SlotRow, Tables, TypeKind, VariantFieldRow, VariantRow, WriteRow,
};

/// Every table and pool, in order.
pub(super) fn write_plan(w: &mut W, tables: &Tables) -> Result<(), BytesError> {
    // A new table? Write it here and in the reader below, then see README.md in this folder.
    let Tables {
        header,
        types,
        fields,
        rules,
        enum_values,
        // Worked out when a plan loads, never written.
        word_order: _,
        variants,
        variant_fields,
        // Worked out when a plan loads, never written.
        variant_order: _,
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
        anchors,
        overlays,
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
    header::write_header(w, header);
    w.list("types", types, MOST_ROWS, write_type)?;
    w.list("fields", fields, MOST_ROWS, write_field)?;
    w.list("rules", rules, MOST_ROWS, write_rule)?;
    w.list("enum_values", enum_values, MOST_ROWS, write_enum_value)?;
    w.list("variants", variants, MOST_ROWS, write_variant)?;
    w.list("variant_fields", variant_fields, MOST_ROWS, write_variant_field)?;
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
    w.list("islands", islands, MOST_ROWS, flow::write_island)?;
    w.list("anchors", anchors, MOST_ROWS, flow::write_anchor)?;
    w.list("overlays", overlays, MOST_ROWS, flow::write_overlay)?;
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

pub(super) fn read_plan(r: &mut R<'_>) -> ReadResult<Tables> {
    let header = header::read_header(r)?;
    let mut t = Tables::empty(header);
    r.list_into("types", MOST_ROWS, TYPE_BYTES, &mut t.types, read_type)?;
    r.rows_into("fields", &mut t.fields, read_field)?;
    r.rows_into("rules", &mut t.rules, read_rule)?;
    r.rows_into("enum_values", &mut t.enum_values, read_enum_value)?;
    r.rows_into("variants", &mut t.variants, read_variant)?;
    r.rows_into("variant_fields", &mut t.variant_fields, read_variant_field)?;
    r.rows_into("features", &mut t.features, read_feature)?;
    r.rows_into("slots", &mut t.slots, read_slot)?;
    r.rows_into("derives", &mut t.derives, read_derive)?;
    r.rows_into("actions", &mut t.actions, read_action)?;
    r.rows_into("writes", &mut t.writes, read_write)?;
    r.rows_into("components", &mut t.components, flow::read_component)?;
    r.rows_into("props", &mut t.props, flow::read_prop)?;
    r.rows_into("component_slots", &mut t.component_slots, flow::read_own_slot)?;
    r.rows_into("component_actions", &mut t.component_actions, flow::read_component_action)?;
    r.rows_into("bindings", &mut t.bindings, flow::read_binding)?;
    r.rows_into("regions", &mut t.regions, flow::read_region)?;
    r.rows_into("arms", &mut t.arms, flow::read_arm)?;
    r.rows_into("object_arms", &mut t.object_arms, flow::read_object_arm)?;
    r.rows_into("elements", &mut t.elements, flow::read_element)?;
    r.rows_into("element_objects", &mut t.element_objects, flow::read_element_object)?;
    r.rows_into("constants", &mut t.constants, flow::read_constant)?;
    r.rows_into("binding_targets", &mut t.binding_targets, flow::read_binding_target)?;
    r.rows_into("site_constants", &mut t.site_constants, flow::read_site_constant)?;
    r.rows_into("site_targets", &mut t.site_targets, flow::read_site_target)?;
    r.rows_into("exit_animations", &mut t.exit_animations, flow::read_exit_animation)?;
    r.rows_into("exit_objects", &mut t.exit_objects, flow::read_exit_object)?;
    r.rows_into("exit_constants", &mut t.exit_constants, flow::read_constant)?;
    r.rows_into("exit_targets", &mut t.exit_targets, flow::read_exit_target)?;
    r.rows_into("faces", &mut t.faces, flow::read_face)?;
    r.rows_into("face_slots", &mut t.face_slots, flow::read_face_slot)?;
    r.rows_into("follows", &mut t.follows, flow::read_follow)?;
    r.rows_into("follow_parts", &mut t.follow_parts, flow::read_follow_part)?;
    r.rows_into("follow_constants", &mut t.follow_constants, flow::read_constant)?;
    r.rows_into("follow_targets", &mut t.follow_targets, flow::read_follow_target)?;
    r.rows_into("motions", &mut t.motions, flow::read_motion)?;
    r.rows_into("motion_parts", &mut t.motion_parts, flow::read_motion_part)?;
    r.rows_into("motion_constants", &mut t.motion_constants, flow::read_constant)?;
    r.rows_into("motion_targets", &mut t.motion_targets, flow::read_motion_target)?;
    r.rows_into("motion_inputs", &mut t.motion_inputs, flow::read_motion_input)?;
    r.rows_into("motion_triggers", &mut t.motion_triggers, flow::read_motion_trigger)?;
    r.rows_into("arm_props", &mut t.arm_props, flow::read_arm_prop)?;
    r.rows_into("handed", &mut t.handed, flow::read_handed)?;
    r.rows_into("inputs", &mut t.inputs, flow::read_input)?;
    r.rows_into("engine_events", &mut t.engine_events, flow::read_engine_event)?;
    r.rows_into("event_arguments", &mut t.event_arguments, flow::read_event_argument)?;
    r.rows_into("routes", &mut t.routes, flow::read_route)?;
    r.rows_into("route_props", &mut t.route_props, flow::read_route_prop)?;
    t.router = r.optional(flow::read_router)?;
    r.rows_into("stack_routes", &mut t.stack_routes, flow::read_stack_route)?;
    r.rows_into("path_params", &mut t.path_params, flow::read_path_param)?;
    r.rows_into("detents", &mut t.detents, flow::read_detent_row)?;
    r.rows_into("stack_props", &mut t.stack_props, flow::read_stack_prop)?;
    r.rows_into("swipe_controls", &mut t.swipe_controls, flow::read_swipe_control)?;
    r.rows_into("swipe_sides", &mut t.swipe_sides, flow::read_swipe_side)?;
    r.rows_into("islands", &mut t.islands, flow::read_island)?;
    r.rows_into("anchors", &mut t.anchors, flow::read_anchor)?;
    r.rows_into("overlays", &mut t.overlays, flow::read_overlay)?;
    r.rows_into("handlers", &mut t.handlers, flow::read_handler)?;
    r.rows_into("arguments", &mut t.arguments, flow::read_argument)?;
    r.rows_into("entries", &mut t.entries, flow::read_entry)?;
    r.rows_into("exits", &mut t.exits, flow::read_exit)?;
    r.rows_into("entry_wait_reads", &mut t.entry_wait_reads, flow::read_entry_wait_read)?;
    t.goal = r.optional(flow::read_goal)?;
    r.rows_into("externs", &mut t.externs, read_extern)?;
    r.rows_into("mutations", &mut t.mutations, read_mutation)?;
    r.rows_into("refreshes", &mut t.refreshes, read_refresh)?;
    r.rows_into("reads", &mut t.reads, read_read)?;
    r.rows_into("prepared", &mut t.prepared, read_prepared)?;
    r.rows_into("resources", &mut t.resources, known::read_resource)?;
    r.rows_into("facts", &mut t.facts, known::read_fact)?;
    r.rows_into("tasks", &mut t.tasks, known::read_task)?;
    r.list_into("hearings", MOST_ROWS, scene::HEARING_BYTES, &mut t.hearings, scene::read_hearing)?;
    r.list_into("assets", MOST_ROWS, scene::ASSET_BYTES, &mut t.assets, scene::read_asset)?;
    r.list_into("transitions", MOST_ROWS, scene::TRANSITION_BYTES, &mut t.transitions, scene::read_transition)?;
    r.list_into("shared_elements", MOST_ROWS, scene::SHARED_ELEMENT_BYTES, &mut t.shared_elements, scene::read_shared_element)?;
    r.list_into("strings", MOST_ROWS, TEXT_BYTES, &mut t.strings, |r| r.text("string", MAX_VALUE_SIZE))?;
    r.list_into("code", MOST_ROWS, instr::INSTR_BYTES, &mut t.code, instr::read_instr)?;
    r.list_into("data", MOST_ROWS, value::VALUE_BYTES, &mut t.data, R::value)?;
    Ok(t)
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
        TypeKind::TaggedEnum { variants } => {
            w.u8(n::TAGGED_ENUM);
            write_rows(w, *variants);
        }
    }
    Ok(())
}

fn read_type(r: &mut R<'_>) -> ReadResult<TypeKind> {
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
            label: read_opt_id(r)?,
        },
        n::LIST => TypeKind::List(read_id(r)?),
        n::OPTIONAL => TypeKind::Optional(read_id(r)?),
        n::MAP => {
            let key = read_id(r)?;
            let value = read_id(r)?;
            TypeKind::Map { key, value }
        }
        n::TAGGED_ENUM => TypeKind::TaggedEnum { variants: read_rows(r)? },
        found => return r.unknown(TagTable::TypeKind, found),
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

fn read_rule(r: &mut R<'_>) -> ReadResult<RuleRow> {
    use super::codes::rule_kind as n;
    let field = read_id(r)?;
    let kind = match r.u8()? {
        n::REQUIRED => RuleKind::Required,
        n::FORMAT => RuleKind::Format(r.tag(TagTable::Format, codes::format_of)?),
        n::LEAST => RuleKind::Least(r.float()?),
        n::MOST => RuleKind::Most(r.float()?),
        found => return r.unknown(TagTable::RuleKind, found),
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

fn read_field(r: &mut R<'_>) -> ReadResult<FieldRow> {
    let shape = read_id(r)?;
    let name = read_id(r)?;
    let ty = read_id(r)?;
    let label = read_opt_id(r)?;
    Ok(FieldRow { shape, name, ty, label })
}

fn write_enum_value(w: &mut W, row: &EnumValueRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let EnumValueRow { of, name } = row;
    write_id(w, *of);
    write_id(w, *name);
    Ok(())
}

fn read_enum_value(r: &mut R<'_>) -> ReadResult<EnumValueRow> {
    let of = read_id(r)?;
    let name = read_id(r)?;
    Ok(EnumValueRow { of, name })
}

fn write_variant(w: &mut W, row: &VariantRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let VariantRow { enum_ty, name, fields } = row;
    write_id(w, *enum_ty);
    write_id(w, *name);
    write_rows(w, *fields);
    Ok(())
}

fn read_variant(r: &mut R<'_>) -> ReadResult<VariantRow> {
    let enum_ty = read_id(r)?;
    let name = read_id(r)?;
    let fields = read_rows(r)?;
    Ok(VariantRow { enum_ty, name, fields })
}

fn write_variant_field(w: &mut W, row: &VariantFieldRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let VariantFieldRow { variant, name, ty } = row;
    write_id(w, *variant);
    write_id(w, *name);
    write_id(w, *ty);
    Ok(())
}

fn read_variant_field(r: &mut R<'_>) -> ReadResult<VariantFieldRow> {
    let variant = read_id(r)?;
    let name = read_id(r)?;
    let ty = read_id(r)?;
    Ok(VariantFieldRow { variant, name, ty })
}

fn write_feature(w: &mut W, row: &FeatureRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let FeatureRow { name } = row;
    write_id(w, *name);
    Ok(())
}

fn read_feature(r: &mut R<'_>) -> ReadResult<FeatureRow> {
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

fn read_slot(r: &mut R<'_>) -> ReadResult<SlotRow> {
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

fn read_derive(r: &mut R<'_>) -> ReadResult<DeriveRow> {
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

fn read_action(r: &mut R<'_>) -> ReadResult<ActionRow> {
    let name = read_id(r)?;
    let params = read_id(r)?;
    let writes = read_rows(r)?;
    let body = read_code(r)?;
    let home = r.tag(TagTable::Home, codes::home_of)?;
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

fn read_write(r: &mut R<'_>) -> ReadResult<WriteRow> {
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
        AnsweredBy::Function { tool, function } => {
            w.u8(codes::answered_by::FUNCTION);
            write_id(w, *tool);
            write_id(w, *function);
        }
    }
    Ok(())
}

fn read_extern(r: &mut R<'_>) -> ReadResult<ExternRow> {
    let name = read_id(r)?;
    let params = read_id(r)?;
    let place = r.tag(TagTable::Place, codes::place_of)?;
    let answer = read_opt_id(r)?;
    let source = r.flag()?;
    let by = match r.u8()? {
        codes::answered_by::APP => AnsweredBy::App,
        codes::answered_by::STEPS => AnsweredBy::Steps,
        codes::answered_by::LIBRARY => AnsweredBy::Library(read_id(r)?),
        codes::answered_by::FUNCTION => AnsweredBy::Function {
            tool: read_id(r)?,
            function: read_id(r)?,
        },
        found => return r.unknown(TagTable::AnsweredBy, found),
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
        then_takes_value,
        else_action,
        else_takes_failure,
        refreshes,
    } = row;
    write_id(w, *name);
    write_id(w, *ty);
    w.u8(codes::mode(*mode));
    if let Some(then) = w.mark(*then) {
        write_id(w, then);
    }
    w.flag(*then_takes_value);
    if let Some(else_action) = w.mark(*else_action) {
        write_id(w, else_action);
    }
    w.flag(*else_takes_failure);
    write_rows(w, *refreshes);
    Ok(())
}

fn read_mutation(r: &mut R<'_>) -> ReadResult<MutationRow> {
    let name = read_id(r)?;
    let ty = read_id(r)?;
    let mode = r.tag(TagTable::Mode, codes::mode_of)?;
    let then = read_opt_id(r)?;
    let then_takes_value = r.flag()?;
    let else_action = read_opt_id(r)?;
    let else_takes_failure = r.flag()?;
    let refreshes = read_rows(r)?;
    Ok(MutationRow {
        name,
        ty,
        mode,
        then,
        then_takes_value,
        else_action,
        else_takes_failure,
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

fn read_refresh(r: &mut R<'_>) -> ReadResult<RefreshRow> {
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
        retry,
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
    if let Some(retry) = w.mark(*retry) {
        let ReadRetry {
            max_attempts,
            base_ms,
            max_ms,
        } = retry;
        w.u8(max_attempts);
        w.i64(base_ms);
        w.i64(max_ms);
    }
    Ok(())
}

fn read_read(r: &mut R<'_>) -> ReadResult<ReadRow> {
    let name = read_id(r)?;
    let source = read_id(r)?;
    let arguments = read_code(r)?;
    let when = r.optional(read_code)?;
    let position = r.u32()?;
    let transient = r.flag()?;
    let answer = read_opt_id(r)?;
    let retry = r.optional(|r| {
        let max_attempts = r.u8()?;
        let base_ms = r.i64()?;
        let max_ms = r.i64()?;
        Ok(ReadRetry {
            max_attempts,
            base_ms,
            max_ms,
        })
    })?;
    Ok(ReadRow {
        name,
        source,
        arguments,
        when,
        position,
        transient,
        answer,
        retry,
    })
}

fn write_prepared(w: &mut W, row: &PreparedRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let PreparedRow { read } = row;
    write_id(w, *read);
    Ok(())
}

fn read_prepared(r: &mut R<'_>) -> ReadResult<PreparedRow> {
    let read = read_id(r)?;
    Ok(PreparedRow { read })
}
