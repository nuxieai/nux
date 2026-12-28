//! The rows of `flow.rs`: components and what they hold, routes, the
//! router and its rows, handlers, entries, exits and goals.

use super::{BytesError, R, ReadResult, TagTable, W, codes, read_code, read_id, read_opt_id, read_rows, write_code, write_id, write_rows};
use crate::flow::{
    AnchorRow, Answers, ArgumentRow, ArmPropFill, ArmPropRow, ArmRow, BindingRow, ComponentActionRow, ComponentRow, ComponentSystemBars, Detent, DetentRow,
    Does, EngineEventRow, EntryRow, EntryWaitReadRow, EventArgumentRow, ExitAnimationRow, ExitObjectRow, ExitRow, ExitTargetRow, Fill, Frequency, HandedRow, HandlerRow, InputRow, On, OverlayRow,
    OwnSlotRow, PathParamRow, PlanGoal, PropRow, PropType, RegionRow, RoutePropRow, RouteRow, Router, Shows, SlotFill, StackPropRow,
    StackRouteRow, Swipe, SwipeControlRow, SwipeDisabled, SwipeSideRow, IslandRow, ObjectArmRow,
    BindingTargetRow, ConstantRow, ElementAt, ElementObjectRow, ElementRow, EngineValue, FaceRow, FaceSlotRow, Seat, SiteConstantRow, SiteTargetRow, FollowPartRow, FollowRef, FollowRow, FollowTargetRow,
    MotionInputRow, MotionPartRow, MotionRow, MotionTarget, MotionTargetRow, MotionTriggerRow,
};
use crate::limits::{MAX_ROUTE_PARAMS, MAX_VALUE_SIZE};
use crate::property::{Measure, ValueKind};

pub(super) fn write_component(w: &mut W, row: &ComponentRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ComponentRow {
        name,
        props,
        slots,
        actions,
        bindings,
        regions,
        inputs,
        engine_events,
        objects,
        root,
        canvas,
        system_bars,
    } = row;
    write_id(w, *name);
    write_rows(w, *props);
    write_rows(w, *slots);
    write_rows(w, *actions);
    write_rows(w, *bindings);
    write_rows(w, *regions);
    write_rows(w, *inputs);
    write_rows(w, *engine_events);
    w.u32(*objects);
    write_id(w, *root);
    w.u32(*canvas);
    let ComponentSystemBars {
        status_bar,
        home_bar,
        root_color_scheme,
        root_backdrop_light,
        root_backdrop_dark,
    } = system_bars;
    w.u8(codes::status_bar_appearance(*status_bar));
    w.u8(codes::home_bar_appearance(*home_bar));
    w.u8(codes::root_color_scheme(*root_color_scheme));
    w.u32(*root_backdrop_light);
    w.u32(*root_backdrop_dark);
    Ok(())
}

pub(super) fn read_component(r: &mut R<'_>) -> ReadResult<ComponentRow> {
    let name = read_id(r)?;
    let props = read_rows(r)?;
    let slots = read_rows(r)?;
    let actions = read_rows(r)?;
    let bindings = read_rows(r)?;
    let regions = read_rows(r)?;
    let inputs = read_rows(r)?;
    let engine_events = read_rows(r)?;
    let objects = r.u32()?;
    let root = read_id(r)?;
    let canvas = r.u32()?;
    let status_bar = r.tag(TagTable::StatusBarAppearance, codes::status_bar_appearance_of)?;
    let home_bar = r.tag(TagTable::HomeBarAppearance, codes::home_bar_appearance_of)?;
    let root_color_scheme = r.tag(TagTable::RootColorScheme, codes::root_color_scheme_of)?;
    let root_backdrop_light = r.u32()?;
    let root_backdrop_dark = r.u32()?;
    Ok(ComponentRow {
        name,
        props,
        slots,
        actions,
        bindings,
        regions,
        inputs,
        engine_events,
        objects,
        root,
        canvas,
        system_bars: ComponentSystemBars {
            status_bar,
            home_bar,
            root_color_scheme,
            root_backdrop_light,
            root_backdrop_dark,
        },
    })
}

pub(super) fn write_prop(w: &mut W, row: &PropRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let PropRow { component, name, ty } = row;
    write_id(w, *component);
    write_id(w, *name);
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match ty {
        PropType::Value(ty) => {
            w.u8(codes::prop_type::VALUE);
            write_id(w, *ty);
        }
        PropType::Action(shape) => {
            w.u8(codes::prop_type::ACTION);
            write_id(w, *shape);
        }
    }
    Ok(())
}

pub(super) fn read_prop(r: &mut R<'_>) -> ReadResult<PropRow> {
    let component = read_id(r)?;
    let name = read_id(r)?;
    let ty = match r.u8()? {
        codes::prop_type::VALUE => PropType::Value(read_id(r)?),
        codes::prop_type::ACTION => PropType::Action(read_id(r)?),
        found => return r.unknown(TagTable::PropType, found),
    };
    Ok(PropRow { component, name, ty })
}

pub(super) fn write_own_slot(w: &mut W, row: &OwnSlotRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let OwnSlotRow {
        component,
        name,
        ty,
        start,
    } = row;
    write_id(w, *component);
    write_id(w, *name);
    write_id(w, *ty);
    write_code(w, *start);
    Ok(())
}

pub(super) fn read_own_slot(r: &mut R<'_>) -> ReadResult<OwnSlotRow> {
    let component = read_id(r)?;
    let name = read_id(r)?;
    let ty = read_id(r)?;
    let start = read_code(r)?;
    Ok(OwnSlotRow {
        component,
        name,
        ty,
        start,
    })
}

pub(super) fn write_component_action(w: &mut W, row: &ComponentActionRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ComponentActionRow {
        component,
        name,
        params,
        body,
    } = row;
    write_id(w, *component);
    write_id(w, *name);
    write_id(w, *params);
    write_code(w, *body);
    Ok(())
}

pub(super) fn read_component_action(r: &mut R<'_>) -> ReadResult<ComponentActionRow> {
    let component = read_id(r)?;
    let name = read_id(r)?;
    let params = read_id(r)?;
    let body = read_code(r)?;
    Ok(ComponentActionRow {
        component,
        name,
        params,
        body,
    })
}

pub(super) fn write_binding(w: &mut W, row: &BindingRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let BindingRow {
        component,
        object,
        key,
        value,
        when,
    } = row;
    write_id(w, *component);
    write_id(w, *object);
    write_id(w, *key);
    write_code(w, *value);
    w.u8(codes::when(*when));
    Ok(())
}

pub(super) fn read_binding(r: &mut R<'_>) -> ReadResult<BindingRow> {
    let component = read_id(r)?;
    let object = read_id(r)?;
    let key = read_id(r)?;
    let value = read_code(r)?;
    let when = r.tag(TagTable::When, codes::when_of)?;
    Ok(BindingRow {
        component,
        object,
        key,
        value,
        when,
    })
}

pub(super) fn write_region(w: &mut W, row: &RegionRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let RegionRow {
        component,
        kind,
        subject,
        key,
        item,
        object,
        reset,
        arms,
        seat,
    } = row;
    write_id(w, *component);
    w.u8(codes::region_kind(*kind));
    if let Some(subject) = w.mark(*subject) {
        write_code(w, subject);
    }
    if let Some(key) = w.mark(*key) {
        write_code(w, key);
    }
    if let Some(item) = w.mark(*item) {
        write_id(w, item);
    }
    write_id(w, *object);
    w.flag(*reset);
    write_rows(w, *arms);
    if let Some(seat) = w.mark(*seat) {
        write_seat(w, seat);
    }
    Ok(())
}

pub(super) fn read_region(r: &mut R<'_>) -> ReadResult<RegionRow> {
    let component = read_id(r)?;
    let kind = r.tag(TagTable::RegionKind, codes::region_kind_of)?;
    let subject = r.optional(read_code)?;
    let key = r.optional(read_code)?;
    let item = read_opt_id(r)?;
    let object = read_id(r)?;
    let reset = r.flag()?;
    let arms = read_rows(r)?;
    let seat = r.optional(read_seat)?;
    Ok(RegionRow {
        component,
        kind,
        subject,
        key,
        item,
        object,
        reset,
        arms,
        seat,
    })
}

pub(super) fn write_arm(w: &mut W, row: &ArmRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ArmRow { region, route, shows, site, slot } = row;
    write_id(w, *region);
    w.u8(codes::arm_route(*route));
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match shows {
        Shows::Object(object) => {
            w.u8(codes::shows::OBJECT);
            write_id(w, *object);
        }
        Shows::Component { component, props } => {
            w.u8(codes::shows::COMPONENT);
            write_id(w, *component);
            write_rows(w, *props);
        }
    }
    write_rows(w, *site);
    if let Some(SlotFill { component, props }) = w.mark(*slot) {
        write_id(w, component);
        write_rows(w, props);
    }
    Ok(())
}

pub(super) fn read_arm(r: &mut R<'_>) -> ReadResult<ArmRow> {
    let region = read_id(r)?;
    let route = r.tag(TagTable::ArmRoute, codes::arm_route_of)?;
    let shows = match r.u8()? {
        codes::shows::OBJECT => Shows::Object(read_id(r)?),
        codes::shows::COMPONENT => {
            let component = read_id(r)?;
            let props = read_rows(r)?;
            Shows::Component { component, props }
        }
        found => return r.unknown(TagTable::Shows, found),
    };
    let site = read_rows(r)?;
    let slot = r.optional(|r| {
        let component = read_id(r)?;
        let props = read_rows(r)?;
        Ok(SlotFill { component, props })
    })?;
    Ok(ArmRow { region, route, shows, site, slot })
}

pub(super) fn write_object_arm(w: &mut W, row: &ObjectArmRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ObjectArmRow { component, object, arm } = row;
    write_id(w, *component);
    write_id(w, *object);
    write_id(w, *arm);
    Ok(())
}

pub(super) fn read_object_arm(r: &mut R<'_>) -> ReadResult<ObjectArmRow> {
    let component = read_id(r)?;
    let object = read_id(r)?;
    let arm = read_id(r)?;
    Ok(ObjectArmRow { component, object, arm })
}

pub(super) fn write_element(w: &mut W, row: &ElementRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ElementRow { component, at, objects } = row;
    write_id(w, *component);
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match at {
        ElementAt::Arm(arm) => {
            w.u8(codes::element_at::ARM);
            write_id(w, *arm);
        }
        ElementAt::Instance { holder, seat } => {
            w.u8(codes::element_at::INSTANCE);
            write_id(w, *holder);
            write_seat(w, *seat);
        }
        ElementAt::Under { element, position } => {
            w.u8(codes::element_at::UNDER);
            write_id(w, *element);
            w.u32(*position);
        }
    }
    write_rows(w, *objects);
    Ok(())
}

pub(super) fn read_element(r: &mut R<'_>) -> ReadResult<ElementRow> {
    let component = read_id(r)?;
    let at = match r.u8()? {
        codes::element_at::ARM => ElementAt::Arm(read_id(r)?),
        codes::element_at::INSTANCE => {
            let holder = read_id(r)?;
            let seat = read_seat(r)?;
            ElementAt::Instance { holder, seat }
        }
        codes::element_at::UNDER => {
            let element = read_id(r)?;
            let position = r.u32()?;
            ElementAt::Under { element, position }
        }
        found => return r.unknown(TagTable::ElementAt, found),
    };
    let objects = read_rows(r)?;
    Ok(ElementRow { component, at, objects })
}

/// A seat: the sibling it comes after, an optional object; its order, a
/// `u32`.
fn write_seat(w: &mut W, seat: Seat) {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let Seat { after, order } = seat;
    if let Some(after) = w.mark(after) {
        write_id(w, after);
    }
    w.u32(order);
}

fn read_seat(r: &mut R<'_>) -> ReadResult<Seat> {
    let after = read_opt_id(r)?;
    let order = r.u32()?;
    Ok(Seat { after, order })
}

pub(super) fn write_element_object(w: &mut W, row: &ElementObjectRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ElementObjectRow { kind, parent, constants, object } = row;
    w.u16(*kind);
    if let Some(parent) = w.mark(*parent) {
        w.u32(parent);
    }
    write_rows(w, *constants);
    if let Some(object) = w.mark(*object) {
        write_id(w, object);
    }
    Ok(())
}

pub(super) fn read_element_object(r: &mut R<'_>) -> ReadResult<ElementObjectRow> {
    let kind = r.u16()?;
    let parent = r.optional_u32()?;
    let constants = read_rows(r)?;
    let object = read_opt_id(r)?;
    Ok(ElementObjectRow { kind, parent, constants, object })
}

fn write_engine_value(w: &mut W, value: &EngineValue) -> Result<(), BytesError> {
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match value {
        EngineValue::Number(number) => {
            w.u8(codes::engine_value::NUMBER);
            w.u32(number.to_bits());
        }
        EngineValue::Unsigned(number) => {
            w.u8(codes::engine_value::UNSIGNED);
            w.u32(*number);
        }
        EngineValue::Bool(yes) => {
            w.u8(codes::engine_value::BOOL);
            w.flag(*yes);
        }
        EngineValue::Color(color) => {
            w.u8(codes::engine_value::COLOR);
            w.u32(*color);
        }
        EngineValue::Text(text) => {
            w.u8(codes::engine_value::TEXT);
            write_id(w, *text);
        }
        EngineValue::Bytes(bytes) => {
            w.u8(codes::engine_value::BYTES);
            w.len("bytes", bytes.len(), MAX_VALUE_SIZE)?;
            w.raw(bytes);
        }
        EngineValue::Object(position) => {
            w.u8(codes::engine_value::OBJECT);
            w.u32(*position);
        }
        EngineValue::Asset(name) => {
            w.u8(codes::engine_value::ASSET);
            write_id(w, *name);
        }
    }
    Ok(())
}

fn read_engine_value(r: &mut R<'_>) -> ReadResult<EngineValue> {
    Ok(match r.u8()? {
        codes::engine_value::NUMBER => EngineValue::Number(f32::from_bits(r.u32()?)),
        codes::engine_value::UNSIGNED => EngineValue::Unsigned(r.u32()?),
        codes::engine_value::BOOL => EngineValue::Bool(r.flag()?),
        codes::engine_value::COLOR => EngineValue::Color(r.u32()?),
        codes::engine_value::TEXT => EngineValue::Text(read_id(r)?),
        codes::engine_value::BYTES => EngineValue::Bytes(r.bytes("bytes", MAX_VALUE_SIZE)?),
        codes::engine_value::OBJECT => EngineValue::Object(r.u32()?),
        codes::engine_value::ASSET => EngineValue::Asset(read_id(r)?),
        found => return r.unknown(TagTable::EngineValue, found),
    })
}

pub(super) fn write_constant(w: &mut W, row: &ConstantRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ConstantRow { property, value } = row;
    w.u16(*property);
    write_engine_value(w, value)
}

pub(super) fn read_constant(r: &mut R<'_>) -> ReadResult<ConstantRow> {
    let property = r.u16()?;
    let value = read_engine_value(r)?;
    Ok(ConstantRow { property, value })
}

pub(super) fn write_binding_target(w: &mut W, row: &BindingTargetRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let BindingTargetRow { binding, element, position, property, kind } = row;
    write_id(w, *binding);
    write_id(w, *element);
    w.u32(*position);
    w.u16(*property);
    write_value_kind(w, *kind);
    Ok(())
}

pub(super) fn read_binding_target(r: &mut R<'_>) -> ReadResult<BindingTargetRow> {
    let binding = read_id(r)?;
    let element = read_id(r)?;
    let position = r.u32()?;
    let property = r.u16()?;
    let kind = read_value_kind(r)?;
    Ok(BindingTargetRow { binding, element, position, property, kind })
}

pub(super) fn write_site_constant(w: &mut W, row: &SiteConstantRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let SiteConstantRow { root, position, property, value } = row;
    w.u32(*root);
    w.u32(*position);
    w.u16(*property);
    write_engine_value(w, value)
}

pub(super) fn read_site_constant(r: &mut R<'_>) -> ReadResult<SiteConstantRow> {
    let root = r.u32()?;
    let position = r.u32()?;
    let property = r.u16()?;
    let value = read_engine_value(r)?;
    Ok(SiteConstantRow { root, position, property, value })
}

pub(super) fn write_site_target(w: &mut W, row: &SiteTargetRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let SiteTargetRow { binding, arm, root, position, property, kind } = row;
    write_id(w, *binding);
    write_id(w, *arm);
    w.u32(*root);
    w.u32(*position);
    w.u16(*property);
    write_value_kind(w, *kind);
    Ok(())
}

pub(super) fn read_site_target(r: &mut R<'_>) -> ReadResult<SiteTargetRow> {
    let binding = read_id(r)?;
    let arm = read_id(r)?;
    let root = r.u32()?;
    let position = r.u32()?;
    let property = r.u16()?;
    let kind = read_value_kind(r)?;
    Ok(SiteTargetRow { binding, arm, root, position, property, kind })
}

pub(super) fn write_exit_animation(w: &mut W, row: &ExitAnimationRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ExitAnimationRow { element, definition, objects, targets } = row;
    write_id(w, *element);
    w.u32(*definition);
    write_rows(w, *objects);
    write_rows(w, *targets);
    Ok(())
}

pub(super) fn read_exit_animation(r: &mut R<'_>) -> ReadResult<ExitAnimationRow> {
    let element = read_id(r)?;
    let definition = r.u32()?;
    let objects = read_rows(r)?;
    let targets = read_rows(r)?;
    Ok(ExitAnimationRow { element, definition, objects, targets })
}

pub(super) fn write_exit_object(w: &mut W, row: &ExitObjectRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ExitObjectRow { kind, constants } = row;
    w.u16(*kind);
    write_rows(w, *constants);
    Ok(())
}

fn write_follow_ref(w: &mut W, target: FollowRef) {
    match target {
        FollowRef::File(object) => {
            w.u8(codes::follow_ref::FILE);
            write_id(w, object);
        }
        FollowRef::Made { element, position } => {
            w.u8(codes::follow_ref::MADE);
            write_id(w, element);
            w.u32(position);
        }
        FollowRef::Presentation => {
            w.u8(codes::follow_ref::PRESENTATION);
        }
    }
}

fn read_follow_ref(r: &mut R<'_>) -> ReadResult<FollowRef> {
    match r.u8()? {
        codes::follow_ref::FILE => Ok(FollowRef::File(read_id(r)?)),
        codes::follow_ref::MADE => {
            let element = read_id(r)?;
            let position = r.u32()?;
            Ok(FollowRef::Made { element, position })
        }
        codes::follow_ref::PRESENTATION => Ok(FollowRef::Presentation),
        found => r.unknown(TagTable::FollowRef, found),
    }
}

pub(super) fn write_follow(w: &mut W, row: &FollowRow) -> Result<(), BytesError> {
    let FollowRow { component, arm, parts, animation, targets, source } = row;
    write_id(w, *component);
    if let Some(arm) = w.mark(*arm) {
        write_id(w, arm);
    }
    write_rows(w, *parts);
    w.u32(*animation);
    write_rows(w, *targets);
    write_follow_ref(w, *source);
    Ok(())
}

pub(super) fn read_follow(r: &mut R<'_>) -> ReadResult<FollowRow> {
    let component = read_id(r)?;
    let arm = read_opt_id(r)?;
    let parts = read_rows(r)?;
    let animation = r.u32()?;
    let targets = read_rows(r)?;
    let source = read_follow_ref(r)?;
    Ok(FollowRow { component, arm, parts, animation, targets, source })
}

pub(super) fn write_follow_part(w: &mut W, row: &FollowPartRow) -> Result<(), BytesError> {
    let FollowPartRow { kind, constants } = row;
    w.u16(*kind);
    write_rows(w, *constants);
    Ok(())
}

fn write_motion_target_value(w: &mut W, target: MotionTarget) {
    match target {
        MotionTarget::File(object) => {
            w.u8(codes::motion_target::FILE);
            write_id(w, object);
        }
        MotionTarget::Made { element, position } => {
            w.u8(codes::motion_target::MADE);
            write_id(w, element);
            w.u32(position);
        }
        MotionTarget::Part(part) => {
            w.u8(codes::motion_target::PART);
            w.u32(part);
        }
    }
}

fn read_motion_target_value(r: &mut R<'_>) -> ReadResult<MotionTarget> {
    match r.u8()? {
        codes::motion_target::FILE => Ok(MotionTarget::File(read_id(r)?)),
        codes::motion_target::MADE => {
            let element = read_id(r)?;
            let position = r.u32()?;
            Ok(MotionTarget::Made { element, position })
        }
        codes::motion_target::PART => Ok(MotionTarget::Part(r.u32()?)),
        found => r.unknown(TagTable::MotionTarget, found),
    }
}

pub(super) fn write_motion(w: &mut W, row: &MotionRow) -> Result<(), BytesError> {
    let MotionRow { component, arm, parts, definition, targets, inputs, triggers, has_events } = row;
    write_id(w, *component);
    if let Some(arm) = w.mark(*arm) {
        write_id(w, arm);
    }
    write_rows(w, *parts);
    w.u32(*definition);
    write_rows(w, *targets);
    write_rows(w, *inputs);
    write_rows(w, *triggers);
    w.flag(*has_events);
    Ok(())
}

pub(super) fn read_motion(r: &mut R<'_>) -> ReadResult<MotionRow> {
    let component = read_id(r)?;
    let arm = read_opt_id(r)?;
    let parts = read_rows(r)?;
    let definition = r.u32()?;
    let targets = read_rows(r)?;
    let inputs = read_rows(r)?;
    let triggers = read_rows(r)?;
    let has_events = r.flag()?;
    Ok(MotionRow { component, arm, parts, definition, targets, inputs, triggers, has_events })
}

pub(super) fn write_motion_part(w: &mut W, row: &MotionPartRow) -> Result<(), BytesError> {
    let MotionPartRow { kind, constants } = row;
    w.u16(*kind);
    write_rows(w, *constants);
    Ok(())
}

pub(super) fn read_motion_part(r: &mut R<'_>) -> ReadResult<MotionPartRow> {
    let kind = r.u16()?;
    let constants = read_rows(r)?;
    Ok(MotionPartRow { kind, constants })
}

pub(super) fn write_motion_target(w: &mut W, row: &MotionTargetRow) -> Result<(), BytesError> {
    write_motion_target_value(w, row.target);
    Ok(())
}

pub(super) fn read_motion_target(r: &mut R<'_>) -> ReadResult<MotionTargetRow> {
    Ok(MotionTargetRow { target: read_motion_target_value(r)? })
}

pub(super) fn write_motion_input(w: &mut W, row: &MotionInputRow) -> Result<(), BytesError> {
    let MotionInputRow { input, part } = row;
    write_id(w, *input);
    w.u32(*part);
    Ok(())
}

pub(super) fn read_motion_input(r: &mut R<'_>) -> ReadResult<MotionInputRow> {
    let input = read_id(r)?;
    let part = r.u32()?;
    Ok(MotionInputRow { input, part })
}

pub(super) fn write_motion_trigger(w: &mut W, row: &MotionTriggerRow) -> Result<(), BytesError> {
    let MotionTriggerRow { object, trigger, part } = row;
    write_id(w, *object);
    write_id(w, *trigger);
    w.u32(*part);
    Ok(())
}

pub(super) fn read_motion_trigger(r: &mut R<'_>) -> ReadResult<MotionTriggerRow> {
    let object = read_id(r)?;
    let trigger = read_id(r)?;
    let part = r.u32()?;
    Ok(MotionTriggerRow { object, trigger, part })
}

pub(super) fn read_exit_object(r: &mut R<'_>) -> ReadResult<ExitObjectRow> {
    let kind = r.u16()?;
    let constants = read_rows(r)?;
    Ok(ExitObjectRow { kind, constants })
}

pub(super) fn write_exit_target(w: &mut W, row: &ExitTargetRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ExitTargetRow { element, position } = row;
    write_id(w, *element);
    w.u32(*position);
    Ok(())
}

pub(super) fn read_exit_target(r: &mut R<'_>) -> ReadResult<ExitTargetRow> {
    let element = read_id(r)?;
    let position = r.u32()?;
    Ok(ExitTargetRow { element, position })
}

pub(super) fn write_face(w: &mut W, row: &FaceRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let FaceRow { slots } = row;
    write_rows(w, *slots);
    Ok(())
}

pub(super) fn read_face(r: &mut R<'_>) -> ReadResult<FaceRow> {
    let slots = read_rows(r)?;
    Ok(FaceRow { slots })
}

pub(super) fn write_face_slot(w: &mut W, row: &FaceSlotRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let FaceSlotRow { weights, italic, asset } = row;
    w.u64(weights.0.to_bits());
    w.u64(weights.1.to_bits());
    w.flag(*italic);
    write_id(w, *asset);
    Ok(())
}

pub(super) fn read_face_slot(r: &mut R<'_>) -> ReadResult<FaceSlotRow> {
    let min = r.float()?;
    let max = r.float()?;
    let italic = r.flag()?;
    let asset = read_id(r)?;
    Ok(FaceSlotRow { weights: (min, max), italic, asset })
}

pub(super) fn read_follow_part(r: &mut R<'_>) -> ReadResult<FollowPartRow> {
    let kind = r.u16()?;
    let constants = read_rows(r)?;
    Ok(FollowPartRow { kind, constants })
}

pub(super) fn write_follow_target(w: &mut W, row: &FollowTargetRow) -> Result<(), BytesError> {
    let FollowTargetRow { target } = row;
    write_follow_ref(w, *target);
    Ok(())
}

pub(super) fn read_follow_target(r: &mut R<'_>) -> ReadResult<FollowTargetRow> {
    let target = read_follow_ref(r)?;
    Ok(FollowTargetRow { target })
}

/// A value kind: its case's number, then what it carries.
fn write_value_kind(w: &mut W, kind: ValueKind) {
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    use codes::value_kind as k;
    match kind {
        ValueKind::Number => w.u8(k::NUMBER),
        ValueKind::Size => w.u8(k::SIZE),
        ValueKind::Unsigned => w.u8(k::UNSIGNED),
        ValueKind::Bool => w.u8(k::BOOL),
        ValueKind::Color => w.u8(k::COLOR),
        ValueKind::Faded => w.u8(k::FADED),
        ValueKind::Text => w.u8(k::TEXT),
        ValueKind::TextRole => w.u8(k::TEXT_ROLE),
        ValueKind::Role => w.u8(k::ROLE),
        ValueKind::Enablable => w.u8(k::ENABLABLE),
        ValueKind::CheckState => w.u8(k::CHECK_STATE),
        ValueKind::FocusFlags => w.u8(k::FOCUS_FLAGS),
        ValueKind::PlatformOpacity => w.u8(k::PLATFORM_OPACITY),
        ValueKind::PlatformDisplay => w.u8(k::PLATFORM_DISPLAY),
        ValueKind::Weight => w.u8(k::WEIGHT),
        ValueKind::LineHeight => w.u8(k::LINE_HEIGHT),
        ValueKind::Share => w.u8(k::SHARE),
        ValueKind::SizeKind => w.u8(k::SIZE_KIND),
        ValueKind::BasisKind => w.u8(k::BASIS_KIND),
        ValueKind::FlexShrink => w.u8(k::FLEX_SHRINK),
        ValueKind::FlexBasisLength => w.u8(k::FLEX_BASIS_LENGTH),
        ValueKind::LimitKind => w.u8(k::LIMIT_KIND),
        ValueKind::InsetKind => w.u8(k::INSET_KIND),
        ValueKind::Points(measure) => {
            w.u8(k::POINTS);
            write_measure(w, measure);
        }
        ValueKind::Percent(measure) => {
            w.u8(k::PERCENT);
            write_measure(w, measure);
        }
        ValueKind::Keyword(words) => {
            w.u8(k::KEYWORD);
            w.u8(codes::keywords(words));
        }
        ValueKind::Face(table) => {
            w.u8(k::FACE);
            w.u32(table);
        }
        ValueKind::Fraction => w.u8(k::FRACTION),
        ValueKind::GradientStop { stop, after } => {
            w.u8(k::GRADIENT_STOP);
            w.u32(stop);
            w.flag(after);
        }
        ValueKind::Shadow(part) => {
            w.u8(k::SHADOW);
            w.u8(codes::shadow_part(part));
        }
        ValueKind::Filter(part) => {
            w.u8(k::FILTER);
            w.u8(codes::filter_part(part));
        }
        ValueKind::ImageAsset => w.u8(k::IMAGE_ASSET),
        ValueKind::VideoAsset => w.u8(k::VIDEO_ASSET),
        ValueKind::PlaybackRate => w.u8(k::PLAYBACK_RATE),
        ValueKind::FlightKey => w.u8(k::FLIGHT_KEY),
    }
}

fn read_value_kind(r: &mut R<'_>) -> ReadResult<ValueKind> {
    use codes::value_kind as k;
    Ok(match r.u8()? {
        k::NUMBER => ValueKind::Number,
        k::SIZE => ValueKind::Size,
        k::UNSIGNED => ValueKind::Unsigned,
        k::BOOL => ValueKind::Bool,
        k::COLOR => ValueKind::Color,
        k::FADED => ValueKind::Faded,
        k::TEXT => ValueKind::Text,
        k::TEXT_ROLE => ValueKind::TextRole,
        k::ROLE => ValueKind::Role,
        k::ENABLABLE => ValueKind::Enablable,
        k::CHECK_STATE => ValueKind::CheckState,
        k::FOCUS_FLAGS => ValueKind::FocusFlags,
        k::PLATFORM_OPACITY => ValueKind::PlatformOpacity,
        k::PLATFORM_DISPLAY => ValueKind::PlatformDisplay,
        k::WEIGHT => ValueKind::Weight,
        k::LINE_HEIGHT => ValueKind::LineHeight,
        k::SHARE => ValueKind::Share,
        k::SIZE_KIND => ValueKind::SizeKind,
        k::BASIS_KIND => ValueKind::BasisKind,
        k::FLEX_SHRINK => ValueKind::FlexShrink,
        k::FLEX_BASIS_LENGTH => ValueKind::FlexBasisLength,
        k::LIMIT_KIND => ValueKind::LimitKind,
        k::INSET_KIND => ValueKind::InsetKind,
        k::POINTS => ValueKind::Points(read_measure(r)?),
        k::PERCENT => ValueKind::Percent(read_measure(r)?),
        k::KEYWORD => ValueKind::Keyword(r.tag(TagTable::Keywords, codes::keywords_of)?),
        k::FACE => ValueKind::Face(r.u32()?),
        k::FRACTION => ValueKind::Fraction,
        k::GRADIENT_STOP => ValueKind::GradientStop { stop: r.u32()?, after: r.flag()? },
        k::SHADOW => ValueKind::Shadow(r.tag(TagTable::ShadowPart, codes::shadow_part_of)?),
        k::FILTER => ValueKind::Filter(r.tag(TagTable::FilterPart, codes::filter_part_of)?),
        k::IMAGE_ASSET => ValueKind::ImageAsset,
        k::VIDEO_ASSET => ValueKind::VideoAsset,
        k::PLAYBACK_RATE => ValueKind::PlaybackRate,
        k::FLIGHT_KEY => ValueKind::FlightKey,
        found => return r.unknown(TagTable::ValueKind, found),
    })
}

/// A length's part: the side, a `u8`; whether it is at least 0, a yes or
/// no.
fn write_measure(w: &mut W, measure: Measure) {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let Measure { side, floor } = measure;
    w.u8(side);
    w.flag(floor);
}

fn read_measure(r: &mut R<'_>) -> ReadResult<Measure> {
    let side = r.u8()?;
    let floor = r.flag()?;
    Ok(Measure { side, floor })
}

pub(super) fn write_arm_prop(w: &mut W, row: &ArmPropRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ArmPropRow { arm, fill } = row;
    write_id(w, *arm);
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match fill {
        ArmPropFill::Value(value) => {
            w.u8(codes::arm_prop_fill::VALUE);
            write_code(w, *value);
        }
        ArmPropFill::Action { does, values } => {
            w.u8(codes::arm_prop_fill::ACTION);
            write_does(w, *does);
            write_rows(w, *values);
        }
    }
    Ok(())
}

pub(super) fn read_arm_prop(r: &mut R<'_>) -> ReadResult<ArmPropRow> {
    let arm = read_id(r)?;
    let fill = match r.u8()? {
        codes::arm_prop_fill::VALUE => ArmPropFill::Value(read_code(r)?),
        codes::arm_prop_fill::ACTION => {
            let does = read_does(r)?;
            let values = read_rows(r)?;
            ArmPropFill::Action { does, values }
        }
        found => return r.unknown(TagTable::ArmPropFill, found),
    };
    Ok(ArmPropRow { arm, fill })
}

pub(super) fn write_handed(w: &mut W, row: &HandedRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let HandedRow { fill, body } = row;
    write_id(w, *fill);
    write_code(w, *body);
    Ok(())
}

pub(super) fn read_handed(r: &mut R<'_>) -> ReadResult<HandedRow> {
    let fill = read_id(r)?;
    let body = read_code(r)?;
    Ok(HandedRow { fill, body })
}

pub(super) fn write_input(w: &mut W, row: &InputRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let InputRow {
        component,
        object,
        input,
        ty,
        value,
    } = row;
    write_id(w, *component);
    write_id(w, *object);
    write_id(w, *input);
    write_id(w, *ty);
    write_code(w, *value);
    Ok(())
}

pub(super) fn read_input(r: &mut R<'_>) -> ReadResult<InputRow> {
    let component = read_id(r)?;
    let object = read_id(r)?;
    let input = read_id(r)?;
    let ty = read_id(r)?;
    let value = read_code(r)?;
    Ok(InputRow {
        component,
        object,
        input,
        ty,
        value,
    })
}

pub(super) fn write_engine_event(w: &mut W, row: &EngineEventRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let EngineEventRow {
        component,
        object,
        event,
        values,
        does,
        arguments,
    } = row;
    write_id(w, *component);
    write_id(w, *object);
    write_id(w, *event);
    write_id(w, *values);
    write_does(w, *does);
    write_rows(w, *arguments);
    Ok(())
}

pub(super) fn read_engine_event(r: &mut R<'_>) -> ReadResult<EngineEventRow> {
    let component = read_id(r)?;
    let object = read_id(r)?;
    let event = read_id(r)?;
    let values = read_id(r)?;
    let does = read_does(r)?;
    let arguments = read_rows(r)?;
    Ok(EngineEventRow {
        component,
        object,
        event,
        values,
        does,
        arguments,
    })
}

pub(super) fn write_event_argument(w: &mut W, row: &EventArgumentRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let EventArgumentRow { event, body } = row;
    write_id(w, *event);
    write_code(w, *body);
    Ok(())
}

pub(super) fn read_event_argument(r: &mut R<'_>) -> ReadResult<EventArgumentRow> {
    let event = read_id(r)?;
    let body = read_code(r)?;
    Ok(EventArgumentRow { event, body })
}

pub(super) fn write_route(w: &mut W, row: &RouteRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let RouteRow {
        name,
        component,
        presentation,
        close,
        props,
    } = row;
    write_id(w, *name);
    write_id(w, *component);
    w.u8(codes::presentation(*presentation));
    if let Some(close) = w.mark(*close) {
        write_id(w, close);
    }
    write_rows(w, *props);
    Ok(())
}

pub(super) fn read_route(r: &mut R<'_>) -> ReadResult<RouteRow> {
    let name = read_id(r)?;
    let component = read_id(r)?;
    let presentation = r.tag(TagTable::Presentation, codes::presentation_of)?;
    let close = read_opt_id(r)?;
    let props = read_rows(r)?;
    Ok(RouteRow {
        name,
        component,
        presentation,
        close,
        props,
    })
}

pub(super) fn write_route_prop(w: &mut W, row: &RoutePropRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let RoutePropRow { route, fill } = row;
    write_id(w, *route);
    write_fill(w, *fill);
    Ok(())
}

pub(super) fn read_route_prop(r: &mut R<'_>) -> ReadResult<RoutePropRow> {
    let route = read_id(r)?;
    let fill = read_fill(r)?;
    Ok(RoutePropRow { route, fill })
}

/// The router, after its optional's mark.
pub(super) fn write_router(w: &mut W, router: &Router) {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let Router { slot, location, notfound, navigate } = router;
    write_id(w, *slot);
    if let Some(location) = w.mark(*location) {
        write_id(w, location);
    }
    if let Some(notfound) = w.mark(*notfound) {
        write_id(w, notfound);
    }
    if let Some(navigate) = w.mark(*navigate) {
        write_id(w, navigate);
    }
}

pub(super) fn read_router(r: &mut R<'_>) -> ReadResult<Router> {
    let slot = read_id(r)?;
    let location = read_opt_id(r)?;
    let notfound = read_opt_id(r)?;
    let navigate = read_opt_id(r)?;
    Ok(Router { slot, location, notfound, navigate })
}

pub(super) fn write_stack_route(w: &mut W, row: &StackRouteRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let StackRouteRow {
        name,
        path,
        params,
        component,
        presentation,
        detents,
        swipe,
        props,
        parent,
        fills,
        presentationend,
        timing,
        surface,
    } = row;
    write_id(w, *name);
    write_id(w, *path);
    write_rows(w, *params);
    write_id(w, *component);
    w.u8(codes::presentation(*presentation));
    write_rows(w, *detents);
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match swipe {
        Swipe::Unsaid => w.u8(codes::swipe::UNSAID),
        Swipe::None => w.u8(codes::swipe::NONE),
        Swipe::Control { id, mode } => {
            w.u8(codes::swipe::CONTROL);
            write_id(w, *id);
            w.u8(codes::swipe_mode(*mode));
        }
    }
    write_rows(w, *props);
    if let Some(parent) = w.mark(*parent) {
        write_id(w, parent);
    }
    w.list("fills", fills, MAX_ROUTE_PARAMS, |w, position| {
        w.u8(*position);
        Ok(())
    })?;
    if let Some(presentationend) = w.mark(*presentationend) {
        write_id(w, presentationend);
    }
    if let Some(timing) = w.mark(*timing) {
        super::scene::write_presentation_timing(w, timing);
    }
    w.u8(codes::route_surface(*surface));
    Ok(())
}

pub(super) fn read_stack_route(r: &mut R<'_>) -> ReadResult<StackRouteRow> {
    let name = read_id(r)?;
    let path = read_id(r)?;
    let params = read_rows(r)?;
    let component = read_id(r)?;
    let presentation = r.tag(TagTable::Presentation, codes::presentation_of)?;
    let detents = read_rows(r)?;
    let swipe = match r.u8()? {
        codes::swipe::UNSAID => Swipe::Unsaid,
        codes::swipe::NONE => Swipe::None,
        codes::swipe::CONTROL => {
            let id = read_id(r)?;
            let mode = r.tag(TagTable::SwipeMode, codes::swipe_mode_of)?;
            Swipe::Control { id, mode }
        }
        found => return r.unknown(TagTable::Swipe, found),
    };
    let props = read_rows(r)?;
    let parent = read_opt_id(r)?;
    let fills = r.list("fills", MAX_ROUTE_PARAMS, 1, R::u8)?;
    let presentationend = read_opt_id(r)?;
    let timing = r.optional(super::scene::read_presentation_timing)?;
    let surface = r.tag(TagTable::RouteSurface, codes::route_surface_of)?;
    Ok(StackRouteRow {
        name,
        path,
        params,
        component,
        presentation,
        detents,
        swipe,
        props,
        parent,
        fills,
        presentationend,
        timing,
        surface,
    })
}

pub(super) fn write_path_param(w: &mut W, row: &PathParamRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let PathParamRow { route, name } = row;
    write_id(w, *route);
    write_id(w, *name);
    Ok(())
}

pub(super) fn read_path_param(r: &mut R<'_>) -> ReadResult<PathParamRow> {
    let route = read_id(r)?;
    let name = read_id(r)?;
    Ok(PathParamRow { route, name })
}

pub(super) fn write_detent_row(w: &mut W, row: &DetentRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let DetentRow { route, detent } = row;
    write_id(w, *route);
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match detent {
        Detent::Medium => w.u8(codes::detent::MEDIUM),
        Detent::Large => w.u8(codes::detent::LARGE),
        Detent::Points(points) => {
            w.u8(codes::detent::POINTS);
            w.float(*points);
        }
        Detent::Percent(percent) => {
            w.u8(codes::detent::PERCENT);
            w.float(*percent);
        }
        Detent::FitContent => w.u8(codes::detent::FIT_CONTENT),
    }
    Ok(())
}

pub(super) fn read_detent_row(r: &mut R<'_>) -> ReadResult<DetentRow> {
    let route = read_id(r)?;
    let detent = match r.u8()? {
        codes::detent::MEDIUM => Detent::Medium,
        codes::detent::LARGE => Detent::Large,
        codes::detent::POINTS => Detent::Points(r.float()?),
        codes::detent::PERCENT => Detent::Percent(r.float()?),
        codes::detent::FIT_CONTENT => Detent::FitContent,
        found => return r.unknown(TagTable::Detent, found),
    };
    Ok(DetentRow { route, detent })
}

pub(super) fn write_stack_prop(w: &mut W, row: &StackPropRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let StackPropRow { route, fill } = row;
    write_id(w, *route);
    write_fill(w, *fill);
    Ok(())
}

pub(super) fn read_stack_prop(r: &mut R<'_>) -> ReadResult<StackPropRow> {
    let route = read_id(r)?;
    let fill = read_fill(r)?;
    Ok(StackPropRow { route, fill })
}

pub(super) fn write_swipe_control(w: &mut W, row: &SwipeControlRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let SwipeControlRow {
        component,
        id,
        object,
        handler,
        sides,
        disabled,
    } = row;
    write_id(w, *component);
    write_id(w, *id);
    write_id(w, *object);
    write_id(w, *handler);
    write_rows(w, *sides);
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match disabled {
        SwipeDisabled::Never => w.u8(codes::swipe_disabled::NEVER),
        SwipeDisabled::Always => w.u8(codes::swipe_disabled::ALWAYS),
        SwipeDisabled::Bound(binding) => {
            w.u8(codes::swipe_disabled::BOUND);
            write_id(w, *binding);
        }
    }
    Ok(())
}

pub(super) fn read_swipe_control(r: &mut R<'_>) -> ReadResult<SwipeControlRow> {
    let component = read_id(r)?;
    let id = read_id(r)?;
    let object = read_id(r)?;
    let handler = read_id(r)?;
    let sides = read_rows(r)?;
    let disabled = match r.u8()? {
        codes::swipe_disabled::NEVER => SwipeDisabled::Never,
        codes::swipe_disabled::ALWAYS => SwipeDisabled::Always,
        codes::swipe_disabled::BOUND => SwipeDisabled::Bound(read_id(r)?),
        found => return r.unknown(TagTable::SwipeDisabled, found),
    };
    Ok(SwipeControlRow {
        component,
        id,
        object,
        handler,
        sides,
        disabled,
    })
}

pub(super) fn write_swipe_side(w: &mut W, row: &SwipeSideRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let SwipeSideRow { control, region, arm } = row;
    write_id(w, *control);
    write_id(w, *region);
    w.u32(*arm);
    Ok(())
}

pub(super) fn read_swipe_side(r: &mut R<'_>) -> ReadResult<SwipeSideRow> {
    let control = read_id(r)?;
    let region = read_id(r)?;
    let arm = r.u32()?;
    Ok(SwipeSideRow { control, region, arm })
}

pub(super) fn write_island(w: &mut W, row: &IslandRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let IslandRow { component, object, control_kind, appearance, input_kind, maxlength, autofocus, autocomplete, return_key } = row;
    write_id(w, *component);
    write_id(w, *object);
    w.u8(*control_kind);
    w.u8(*appearance);
    w.u8(*input_kind);
    w.u32(*maxlength);
    w.flag(*autofocus);
    w.u8(*autocomplete);
    w.u8(*return_key);
    Ok(())
}

pub(super) fn read_island(r: &mut R<'_>) -> ReadResult<IslandRow> {
    let component = read_id(r)?;
    let object = read_id(r)?;
    let control_kind = r.u8()?;
    let appearance = r.u8()?;
    let input_kind = r.u8()?;
    let maxlength = r.u32()?;
    let autofocus = r.flag()?;
    let autocomplete = r.u8()?;
    let return_key = r.u8()?;
    Ok(IslandRow { component, object, control_kind, appearance, input_kind, maxlength, autofocus, autocomplete, return_key })
}

pub(super) fn write_anchor(w: &mut W, row: &AnchorRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let AnchorRow { component, object, name } = row;
    write_id(w, *component);
    write_id(w, *object);
    write_id(w, *name);
    Ok(())
}

pub(super) fn read_anchor(r: &mut R<'_>) -> ReadResult<AnchorRow> {
    let component = read_id(r)?;
    let object = read_id(r)?;
    let name = read_id(r)?;
    Ok(AnchorRow { component, object, name })
}

pub(super) fn write_overlay(w: &mut W, row: &OverlayRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let OverlayRow {
        component,
        object,
        anchor,
        anchor_name,
        placement,
        offset,
        flip,
        trap_focus,
        dismiss,
    } = row;
    write_id(w, *component);
    write_id(w, *object);
    write_id(w, *anchor);
    write_id(w, *anchor_name);
    w.u8(codes::overlay_placement(*placement));
    w.u32(offset.to_bits());
    w.flag(*flip);
    w.flag(*trap_focus);
    if let Some(handler) = w.mark(dismiss.as_ref()) {
        write_id(w, *handler);
    }
    Ok(())
}

pub(super) fn read_overlay(r: &mut R<'_>) -> ReadResult<OverlayRow> {
    let component = read_id(r)?;
    let object = read_id(r)?;
    let anchor = read_id(r)?;
    let anchor_name = read_id(r)?;
    let placement = r.tag(TagTable::OverlayPlacement, codes::overlay_placement_of)?;
    let offset = f32::from_bits(r.u32()?);
    let flip = r.flag()?;
    let trap_focus = r.flag()?;
    let dismiss = read_opt_id(r)?;
    Ok(OverlayRow {
        component,
        object,
        anchor,
        anchor_name,
        placement,
        offset,
        flip,
        trap_focus,
        dismiss,
    })
}

pub(super) fn write_handler(w: &mut W, row: &HandlerRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let HandlerRow {
        component,
        object,
        event,
        values,
        does,
        arguments,
    } = row;
    write_id(w, *component);
    write_id(w, *object);
    write_id(w, *event);
    write_id(w, *values);
    write_does(w, *does);
    write_rows(w, *arguments);
    Ok(())
}

pub(super) fn read_handler(r: &mut R<'_>) -> ReadResult<HandlerRow> {
    let component = read_id(r)?;
    let object = read_id(r)?;
    let event = read_id(r)?;
    let values = read_id(r)?;
    let does = read_does(r)?;
    let arguments = read_rows(r)?;
    Ok(HandlerRow {
        component,
        object,
        event,
        values,
        does,
        arguments,
    })
}

pub(super) fn write_argument(w: &mut W, row: &ArgumentRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ArgumentRow { handler, body } = row;
    write_id(w, *handler);
    write_code(w, *body);
    Ok(())
}

pub(super) fn read_argument(r: &mut R<'_>) -> ReadResult<ArgumentRow> {
    let handler = read_id(r)?;
    let body = read_code(r)?;
    Ok(ArgumentRow { handler, body })
}

pub(super) fn write_entry(w: &mut W, row: &EntryRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let EntryRow {
        starts,
        on,
        if_,
        frequency,
        action,
        exits,
        within,
        else_,
        answers,
        wait_reads,
        entry_surface,
    } = row;
    w.u8(codes::place(*starts));
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match on {
        On::Event(name) => {
            w.u8(codes::on::EVENT);
            write_id(w, *name);
        }
        On::Becomes(fact) => {
            w.u8(codes::on::BECOMES);
            write_id(w, *fact);
        }
        On::BecomesNot(fact) => {
            w.u8(codes::on::BECOMES_NOT);
            write_id(w, *fact);
        }
        On::Api => w.u8(codes::on::API),
        On::Rest(task) => {
            w.u8(codes::on::REST);
            if let Some(task) = w.mark(*task) {
                write_id(w, task);
            }
        }
    }
    if let Some(condition) = w.mark(*if_) {
        write_code(w, condition);
    }
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match frequency {
        Frequency::Always => w.u8(codes::frequency::ALWAYS),
        Frequency::Once => w.u8(codes::frequency::ONCE),
        Frequency::Every(ms) => {
            w.u8(codes::frequency::EVERY);
            w.i64(*ms);
        }
    }
    write_id(w, *action);
    write_rows(w, *exits);
    if let Some(ms) = w.mark(*within) {
        w.i64(ms);
    }
    if let Some(otherwise) = w.mark(*else_) {
        write_id(w, otherwise);
    }
    if let Some(answers) = w.mark(*answers) {
        // A new field? Write it here and in the reader below, then see README.md in this folder.
        let Answers { send, answer } = answers;
        write_id(w, send);
        if let Some(answer) = w.mark(answer) {
            write_id(w, answer);
        }
    }
    write_rows(w, *wait_reads);
    w.u8(codes::entry_surface(*entry_surface));
    Ok(())
}

pub(super) fn read_entry(r: &mut R<'_>) -> ReadResult<EntryRow> {
    let starts = r.tag(TagTable::Place, codes::place_of)?;
    let on = match r.u8()? {
        codes::on::EVENT => On::Event(read_id(r)?),
        codes::on::BECOMES => On::Becomes(read_id(r)?),
        codes::on::BECOMES_NOT => On::BecomesNot(read_id(r)?),
        codes::on::API => On::Api,
        codes::on::REST => On::Rest(read_opt_id(r)?),
        found => return r.unknown(TagTable::On, found),
    };
    let if_ = r.optional(read_code)?;
    let frequency = match r.u8()? {
        codes::frequency::ALWAYS => Frequency::Always,
        codes::frequency::ONCE => Frequency::Once,
        codes::frequency::EVERY => Frequency::Every(r.i64()?),
        found => return r.unknown(TagTable::Frequency, found),
    };
    let action = read_id(r)?;
    let exits = read_rows(r)?;
    let within = r.optional(R::i64)?;
    let else_ = read_opt_id(r)?;
    let answers = r.optional(|r| {
        let send = read_id(r)?;
        let answer = read_opt_id(r)?;
        Ok(Answers { send, answer })
    })?;
    let wait_reads = read_rows(r)?;
    let entry_surface = r.tag(TagTable::EntrySurface, codes::entry_surface_of)?;
    Ok(EntryRow {
        starts,
        on,
        if_,
        frequency,
        action,
        exits,
        within,
        else_,
        answers,
        wait_reads,
        entry_surface,
    })
}

pub(super) fn write_entry_wait_read(w: &mut W, row: &EntryWaitReadRow) -> Result<(), BytesError> {
    let EntryWaitReadRow { entry, read } = row;
    write_id(w, *entry);
    write_id(w, *read);
    Ok(())
}

pub(super) fn read_entry_wait_read(r: &mut R<'_>) -> ReadResult<EntryWaitReadRow> {
    let entry = read_id(r)?;
    let read = read_id(r)?;
    Ok(EntryWaitReadRow { entry, read })
}

pub(super) fn write_goal(w: &mut W, goal: &PlanGoal) {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let PlanGoal { event, within_ms } = goal;
    write_id(w, *event);
    w.i64(*within_ms);
}

pub(super) fn read_goal(r: &mut R<'_>) -> ReadResult<PlanGoal> {
    let event = read_id(r)?;
    let within_ms = r.i64()?;
    Ok(PlanGoal { event, within_ms })
}

pub(super) fn write_exit(w: &mut W, row: &ExitRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ExitRow { entry, condition } = row;
    write_id(w, *entry);
    write_code(w, *condition);
    Ok(())
}

pub(super) fn read_exit(r: &mut R<'_>) -> ReadResult<ExitRow> {
    let entry = read_id(r)?;
    let condition = read_code(r)?;
    Ok(ExitRow { entry, condition })
}

/// What a handler, an engine event or an arm's action fill does: its
/// case's number, then the position it names, a `u16`.
fn write_does(w: &mut W, does: Does) {
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match does {
        Does::Action(position) => {
            w.u8(codes::does::ACTION);
            w.u16(position);
        }
        Does::Prop(position) => {
            w.u8(codes::does::PROP);
            w.u16(position);
        }
    }
}

fn read_does(r: &mut R<'_>) -> ReadResult<Does> {
    Ok(match r.u8()? {
        codes::does::ACTION => Does::Action(r.u16()?),
        codes::does::PROP => Does::Prop(r.u16()?),
        found => return r.unknown(TagTable::Does, found),
    })
}

/// What a route or a row of the stack gives a prop: its case's number,
/// then a value's code, or a root action and its leading constants.
fn write_fill(w: &mut W, fill: Fill) {
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match fill {
        Fill::Value(value) => {
            w.u8(codes::fill::VALUE);
            write_code(w, value);
        }
        Fill::Action { action, leading } => {
            w.u8(codes::fill::ACTION);
            write_id(w, action);
            write_rows(w, leading);
        }
    }
}

fn read_fill(r: &mut R<'_>) -> ReadResult<Fill> {
    Ok(match r.u8()? {
        codes::fill::VALUE => Fill::Value(read_code(r)?),
        codes::fill::ACTION => {
            let action = read_id(r)?;
            let leading = read_rows(r)?;
            Fill::Action { action, leading }
        }
        found => return r.unknown(TagTable::Fill, found),
    })
}
