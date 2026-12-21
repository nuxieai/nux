//! A stable text dump of a plan, and its name.
//!
//! The dump has one line per row, pool entry and instruction, in table order.
//! It is what a failing test prints and what a person reads to see what a
//! plan holds. It depends on nothing but the tables, so the same plan always
//! dumps the same text on every platform.

use core::fmt::{self, Write};

use crate::ids::Rows;
use crate::instr::{Builtin, Code, Instr, RouterOp};
use crate::flow::{ArmPropFill, Detent, Does, ElementAt, EngineValue, Fill, FollowRef, Frequency, MotionTarget, On, PropType, Seat, Shows, Swipe, SwipeDisabled, When};
use crate::property::{Keywords, Measure, ValueKind};
use crate::ids::ActionId;
use crate::known::{FactRef, Schedule};
use crate::tables::{AnsweredBy, PlanKind, RuleKind, Tables, TypeKind};
use crate::value::Value;

/// A plan's name: a 64-bit FNV-1a hash of its text dump.
///
/// A plan has bytes now (see `bytes`), and its name is still this hash of
/// the dump. A hash of the bytes replaces it when plans are published.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlanName(pub u64);

impl fmt::Display for PlanName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

/// The name, hashed as the dump is written: the dump itself is never held.
pub(crate) fn name_of(t: &Tables) -> PlanName {
    let mut unlimited = u64::MAX;
    metered_name(t, &mut unlimited).unwrap_or(PlanName(0))
}

/// The name, charging one unit of `left` per byte hashed; `None` when `left`
/// runs out first.
pub(crate) fn metered_name(t: &Tables, left: &mut u64) -> Option<PlanName> {
    let mut hasher = Fnv1a {
        hash: Fnv1a::OFFSET,
        left,
    };
    write_dump(&mut hasher, t).ok()?;
    Some(PlanName(hasher.hash))
}

impl Tables {
    /// The stable text dump of these tables, checked or not.
    pub fn dump(&self) -> String {
        dump(self)
    }

    /// The name these tables would have as a plan.
    pub fn name(&self) -> PlanName {
        name_of(self)
    }
}

/// 64-bit FNV-1a over the bytes written to it, one unit of `left` per byte.
/// Writing fails once `left` runs out.
struct Fnv1a<'a> {
    hash: u64,
    left: &'a mut u64,
}

impl Fnv1a<'_> {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
}

impl Write for Fnv1a<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let bytes = u64::try_from(s.len()).unwrap_or(u64::MAX);
        *self.left = self.left.checked_sub(bytes).ok_or(fmt::Error)?;
        for byte in s.bytes() {
            self.hash ^= u64::from(byte);
            self.hash = self.hash.wrapping_mul(Fnv1a::PRIME);
        }
        Ok(())
    }
}

pub(crate) fn dump(t: &Tables) -> String {
    let mut out = String::new();
    // Writing to a String cannot fail.
    let _ = write_dump(&mut out, t);
    out
}

fn write_dump(out: &mut impl Write, t: &Tables) -> fmt::Result {
    let h = &t.header;
    write!(
        out,
        "header level={} app=s{} experience=s{} version={} needs_server={}",
        h.level,
        h.app.0,
        h.experience.0,
        h.version,
        if h.needs_server { "yes" } else { "no" }
    )?;
    // Written only for a server program, so every Experience plan keeps the
    // dump, and so the name, it had before there were two kinds.
    if h.kind != PlanKind::Experience {
        write!(out, " kind={}", h.kind.name())?;
    }
    writeln!(out)?;
    for (i, s) in t.strings.iter().enumerate() {
        write!(out, "string {i} ")?;
        quote(out, s)?;
        out.write_char('\n')?;
    }
    for (i, v) in t.data.iter().enumerate() {
        write!(out, "data {i} ")?;
        value(out, v)?;
        out.write_char('\n')?;
    }
    for (i, kind) in t.types.iter().enumerate() {
        write!(out, "type {i} ")?;
        match kind {
            TypeKind::Number => out.write_str("number")?,
            TypeKind::Boolean => out.write_str("boolean")?,
            TypeKind::Text => out.write_str("text")?,
            TypeKind::Duration => out.write_str("duration")?,
            TypeKind::Moment => out.write_str("moment")?,
            TypeKind::Enum { values } => write!(out, "enum values={}", rows(*values))?,
            TypeKind::Shape { fields, label } => {
                write!(out, "shape fields={}", rows(*fields))?;
                if let Some(label) = label {
                    write!(out, " label=s{}", label.0)?;
                }
            }
            TypeKind::List(item) => write!(out, "list of=t{}", item.0)?,
            TypeKind::Optional(item) => write!(out, "optional of=t{}", item.0)?,
            TypeKind::Map { key, value } => write!(out, "map key=t{} value=t{}", key.0, value.0)?,
        }
        out.write_char('\n')?;
    }
    for (i, f) in t.fields.iter().enumerate() {
        write!(out, "field {i} shape=t{} name=s{} type=t{}", f.shape.0, f.name.0, f.ty.0)?;
        if let Some(label) = f.label {
            write!(out, " label=s{}", label.0)?;
        }
        out.write_char('\n')?;
    }
    // A line only for each rule, so a plan with none dumps as it did
    // before there were rules.
    for (i, rule) in t.rules.iter().enumerate() {
        write!(out, "rule {i} field={} ", rule.field.0)?;
        match rule.kind {
            RuleKind::Required => out.write_str("required")?,
            RuleKind::Format(format) => write!(out, "format={}", format.name())?,
            RuleKind::Least(n) => {
                out.write_str("least=")?;
                number(out, n)?;
            }
            RuleKind::Most(n) => {
                out.write_str("most=")?;
                number(out, n)?;
            }
        }
        out.write_char('\n')?;
    }
    for (i, v) in t.enum_values.iter().enumerate() {
        writeln!(out, "enum_value {i} of=t{} name=s{}", v.of.0, v.name.0)?;
    }
    for (i, f) in t.features.iter().enumerate() {
        writeln!(out, "feature {i} name=s{}", f.name.0)?;
    }
    for (i, s) in t.slots.iter().enumerate() {
        write!(
            out,
            "slot {i} name=s{} type=t{} start={} record={}",
            s.name.0,
            s.ty.0,
            code(s.start),
            if s.in_record { "yes" } else { "no" }
        )?;
        // Written only for a saved slot, so a plan with none keeps its name.
        if s.saved {
            write!(out, " saved=yes")?;
        }
        // Written only for a slot the author marked, so a plan with none
        // keeps its name.
        if s.persist {
            write!(out, " persist=yes")?;
        }
        writeln!(out)?;
    }
    for (i, d) in t.derives.iter().enumerate() {
        writeln!(
            out,
            "derive {i} name=s{} type=t{} body={} fact={}",
            d.name.0,
            d.ty.0,
            code(d.body),
            if d.fact { "yes" } else { "no" }
        )?;
    }
    for (i, a) in t.actions.iter().enumerate() {
        let home = a.home.name();
        writeln!(
            out,
            "action {i} name=s{} params=t{} writes={} body={} home={home}",
            a.name.0,
            a.params.0,
            rows(a.writes),
            code(a.body)
        )?;
    }
    for (i, w) in t.writes.iter().enumerate() {
        writeln!(out, "write {i} action=a{} slot=v{}", w.action.0, w.slot.0)?;
    }
    for (i, c) in t.components.iter().enumerate() {
        writeln!(
            out,
            "component {i} name=s{} props={} slots={} actions={} bindings={} objects={} root=o{}",
            c.name.0,
            rows(c.props),
            rows(c.slots),
            rows(c.actions),
            rows(c.bindings),
            c.objects,
            c.root.0
        )?;
        // A component with no view rows dumps as it did before they were
        // columns, so its plan keeps its name.
        if c.regions.len != 0 || c.inputs.len != 0 || c.engine_events.len != 0 {
            writeln!(
                out,
                "component_view {i} regions={} inputs={} engine_events={}",
                rows(c.regions),
                rows(c.inputs),
                rows(c.engine_events)
            )?;
        }
        if c.canvas != 0 {
            writeln!(out, "component_canvas {i} argb={:08x}", c.canvas)?;
        }
        if c.system_bars != crate::flow::ComponentSystemBars::default() {
            writeln!(
                out,
                "component_system_bars {i} status={} home={} scheme={:?} light={:08x} dark={:08x}",
                c.system_bars.status_bar.as_str(),
                c.system_bars.home_bar.as_str(),
                c.system_bars.root_color_scheme,
                c.system_bars.root_backdrop_light,
                c.system_bars.root_backdrop_dark,
            )?;
        }
    }
    for (i, p) in t.props.iter().enumerate() {
        let ty = match p.ty {
            PropType::Value(ty) => format!("value t{}", ty.0),
            PropType::Action(ty) => format!("action t{}", ty.0),
        };
        writeln!(out, "prop {i} component=c{} name=s{} type={ty}", p.component.0, p.name.0)?;
    }
    for (i, v) in t.component_slots.iter().enumerate() {
        writeln!(
            out,
            "component_slot {i} component=c{} name=s{} type=t{} start={}",
            v.component.0,
            v.name.0,
            v.ty.0,
            code(v.start)
        )?;
    }
    for (i, a) in t.component_actions.iter().enumerate() {
        writeln!(
            out,
            "component_action {i} component=c{} name=s{} params=t{} body={}",
            a.component.0,
            a.name.0,
            a.params.0,
            code(a.body)
        )?;
    }
    for (i, b) in t.bindings.iter().enumerate() {
        let when = match b.when {
            When::Changes => "changes",
            When::EveryFrame => "every_frame",
        };
        writeln!(
            out,
            "binding {i} component=c{} object=o{} key=s{} value={} when={when}",
            b.component.0,
            b.object.0,
            b.key.0,
            code(b.value)
        )?;
    }
    for (i, r) in t.regions.iter().enumerate() {
        let subject = r.subject.map_or_else(|| "none".to_owned(), code);
        let key = r.key.map_or_else(|| "none".to_owned(), code);
        let item = r.item.map_or_else(|| "none".to_owned(), |ty| format!("t{}", ty.0));
        writeln!(
            out,
            "region {i} component=c{} kind={} subject={subject} key={key} item={item} object=o{} reset={} arms={} seat={}",
            r.component.0,
            r.kind.name(),
            r.object.0,
            r.reset,
            rows(r.arms),
            seat_text(r.seat)
        )?;
    }
    for (i, a) in t.arms.iter().enumerate() {
        let shows = match a.shows {
            Shows::Object(o) => format!("object o{}", o.0),
            Shows::Component { component, props } => format!("component c{} props={}", component.0, rows(props)),
        };
        if let Some(slot) = a.slot {
            writeln!(
                out,
                "arm {i} region=r{} route={} shows={shows} site={} slot=c{} slot_props={}",
                a.region.0,
                a.route.name(),
                rows(a.site),
                slot.component.0,
                rows(slot.props)
            )?;
        } else {
            writeln!(out, "arm {i} region=r{} route={} shows={shows} site={}", a.region.0, a.route.name(), rows(a.site))?;
        }
    }
    for (i, one) in t.object_arms.iter().enumerate() {
        writeln!(out, "object_arm {i} component=c{} object=o{} arm=m{}", one.component.0, one.object.0, one.arm.0)?;
    }
    for (i, e) in t.elements.iter().enumerate() {
        let at = match e.at {
            ElementAt::Arm(arm) => format!("arm m{}", arm.0),
            ElementAt::Instance { holder, seat } => format!("instance holder=o{} seat={}", holder.0, seat_text(Some(seat))),
            ElementAt::Under { element, position } => format!("under e{} position={position}", element.0),
        };
        writeln!(out, "element {i} component=c{} objects={} at={at}", e.component.0, rows(e.objects))?;
    }
    for (i, o) in t.element_objects.iter().enumerate() {
        let parent = o.parent.map_or_else(|| "none".to_owned(), |p| p.to_string());
        let object = o.object.map_or_else(|| "none".to_owned(), |o| format!("o{}", o.0));
        writeln!(out, "element_object {i} kind={} parent={parent} object={object} constants={}", o.kind, rows(o.constants))?;
    }
    for (i, c) in t.constants.iter().enumerate() {
        writeln!(out, "constant {i} property={} value={}", c.property, engine_value_text(&c.value))?;
    }
    for (i, b) in t.binding_targets.iter().enumerate() {
        writeln!(
            out,
            "binding_target {i} binding=b{} element=e{} position={} property={} kind={}",
            b.binding.0,
            b.element.0,
            b.position,
            b.property,
            value_kind_text(b.kind)
        )?;
    }
    for (i, c) in t.site_constants.iter().enumerate() {
        writeln!(
            out,
            "site_constant {i} root={} position={} property={} value={}",
            c.root,
            c.position,
            c.property,
            engine_value_text(&c.value)
        )?;
    }
    for (i, s) in t.site_targets.iter().enumerate() {
        writeln!(
            out,
            "site_target {i} binding=b{} arm=m{} root={} position={} property={} kind={}",
            s.binding.0,
            s.arm.0,
            s.root,
            s.position,
            s.property,
            value_kind_text(s.kind)
        )?;
    }
    for (i, e) in t.exit_animations.iter().enumerate() {
        writeln!(
            out,
            "exit_animation {i} element=e{} definition={} objects={} targets={}",
            e.element.0,
            e.definition,
            rows(e.objects),
            rows(e.targets)
        )?;
    }
    for (i, o) in t.exit_objects.iter().enumerate() {
        writeln!(out, "exit_object {i} kind={} constants={}", o.kind, rows(o.constants))?;
    }
    for (i, c) in t.exit_constants.iter().enumerate() {
        writeln!(out, "exit_constant {i} property={} value={}", c.property, engine_value_text(&c.value))?;
    }
    for (i, t_row) in t.exit_targets.iter().enumerate() {
        writeln!(out, "exit_target {i} element=e{} position={}", t_row.element.0, t_row.position)?;
    }
    for (i, f) in t.faces.iter().enumerate() {
        writeln!(out, "face {i} slots={}", rows(f.slots))?;
    }
    for (i, s) in t.face_slots.iter().enumerate() {
        write!(out, "face_slot {i} weights=")?;
        number(out, s.weights.0)?;
        write!(out, "..")?;
        number(out, s.weights.1)?;
        writeln!(out, " italic={} asset=s{}", s.italic, s.asset.0)?;
    }
    let follow_ref_text = |r: FollowRef| match r {
        FollowRef::File(o) => format!("file o{}", o.0),
        FollowRef::Made { element, position } => format!("made e{} position={position}", element.0),
        FollowRef::Presentation => "presentation".to_owned(),
    };
    for (i, f) in t.follows.iter().enumerate() {
        let arm = f.arm.map_or_else(|| "none".to_owned(), |a| format!("m{}", a.0));
        writeln!(
            out,
            "follow {i} component=c{} arm={arm} parts={} animation={} targets={} source={}",
            f.component.0,
            rows(f.parts),
            f.animation,
            rows(f.targets),
            follow_ref_text(f.source)
        )?;
    }
    for (i, p) in t.follow_parts.iter().enumerate() {
        writeln!(out, "follow_part {i} kind={} constants={}", p.kind, rows(p.constants))?;
    }
    for (i, c) in t.follow_constants.iter().enumerate() {
        writeln!(out, "follow_constant {i} property={} value={}", c.property, engine_value_text(&c.value))?;
    }
    for (i, tgt) in t.follow_targets.iter().enumerate() {
        writeln!(out, "follow_target {i} target={}", follow_ref_text(tgt.target))?;
    }
    let motion_target_text = |r: MotionTarget| match r {
        MotionTarget::File(o) => format!("file o{}", o.0),
        MotionTarget::Made { element, position } => format!("made e{} position={position}", element.0),
        MotionTarget::Part(p) => format!("part {p}"),
    };
    for (i, m) in t.motions.iter().enumerate() {
        let arm = m.arm.map_or_else(|| "none".to_owned(), |a| format!("m{}", a.0));
        let triggers = if m.triggers.len > 0 {
            format!(" triggers={}", rows(m.triggers))
        } else {
            String::new()
        };
        writeln!(
            out,
            "motion {i} component=c{} arm={arm} parts={} definition={} targets={} inputs={}{triggers} has_events={}",
            m.component.0,
            rows(m.parts),
            m.definition,
            rows(m.targets),
            rows(m.inputs),
            m.has_events
        )?;
    }
    for (i, p) in t.motion_parts.iter().enumerate() {
        writeln!(out, "motion_part {i} kind={} constants={}", p.kind, rows(p.constants))?;
    }
    for (i, c) in t.motion_constants.iter().enumerate() {
        writeln!(out, "motion_constant {i} property={} value={}", c.property, engine_value_text(&c.value))?;
    }
    for (i, tgt) in t.motion_targets.iter().enumerate() {
        writeln!(out, "motion_target {i} target={}", motion_target_text(tgt.target))?;
    }
    for (i, inp) in t.motion_inputs.iter().enumerate() {
        writeln!(out, "motion_input {i} input={} part={}", inp.input.0, inp.part)?;
    }
    for (i, tr) in t.motion_triggers.iter().enumerate() {
        writeln!(out, "motion_trigger {i} object=o{} trigger=s{} part={}", tr.object.0, tr.trigger.0, tr.part)?;
    }
    for (i, r) in t.arm_props.iter().enumerate() {
        let fill = match r.fill {
            ArmPropFill::Value(c) => format!("value {}", code(c)),
            ArmPropFill::Action { does, values } => format!("does {} values={}", does_text(does), rows(values)),
        };
        writeln!(out, "arm_prop {i} arm=m{} fill={fill}", r.arm.0)?;
    }
    for (i, h) in t.handed.iter().enumerate() {
        writeln!(out, "handed {i} fill=f{} body={}", h.fill.0, code(h.body))?;
    }
    for (i, n) in t.inputs.iter().enumerate() {
        writeln!(
            out,
            "input {i} component=c{} object=o{} input=s{} type=t{} value={}",
            n.component.0,
            n.object.0,
            n.input.0,
            n.ty.0,
            code(n.value)
        )?;
    }
    for (i, e) in t.engine_events.iter().enumerate() {
        let does = does_text(e.does);
        writeln!(
            out,
            "engine_event {i} component=c{} object=o{} event=s{} values=t{} does={does} arguments={}",
            e.component.0,
            e.object.0,
            e.event.0,
            e.values.0,
            rows(e.arguments)
        )?;
    }
    for (i, g) in t.event_arguments.iter().enumerate() {
        writeln!(out, "event_argument {i} event=n{} body={}", g.event.0, code(g.body))?;
    }
    for (i, r) in t.routes.iter().enumerate() {
        writeln!(
            out,
            "route {i} name=s{} component=c{} presentation={} close={} props={}",
            r.name.0,
            r.component.0,
            r.presentation.name(),
            action(r.close),
            rows(r.props)
        )?;
    }
    for (i, r) in t.route_props.iter().enumerate() {
        let fill = match r.fill {
            Fill::Value(c) => format!("value {}", code(c)),
            Fill::Action { action, leading } => format!("action a{} leading={}", action.0, rows(leading)),
        };
        writeln!(out, "route_prop {i} route=p{} fill={fill}", r.route.0)?;
    }
    // A plan with no router writes none of these lines.
    if let Some(router) = t.router {
        // A router with neither row an address reads writes neither, so a
        // plan with neither keeps its dump and its name; the location type
        // likewise, when the plan names none.
        let location = router.location.map_or_else(String::new, |ty| format!(" location=t{}", ty.0));
        let notfound = router.notfound.map_or_else(String::new, |w| format!(" notfound=w{}", w.0));
        let navigate = router.navigate.map_or_else(String::new, |e| format!(" navigate=e{}", e.0));
        writeln!(out, "router slot=v{}{location}{notfound}{navigate}", router.slot.0)?;
    }
    for (i, r) in t.stack_routes.iter().enumerate() {
        let swipe = match r.swipe {
            Swipe::Unsaid => "unsaid".to_owned(),
            Swipe::None => "none".to_owned(),
            Swipe::Control { id, mode } => match mode {
                crate::flow::SwipeMode::ContentLeft => format!("s{}", id.0),
                _ => format!("s{}:{}", id.0, mode.name()),
            },
        };
        // A row nested under none writes no parent, so a plan with no
        // nested rows keeps its dump and its name. A nested row writes its
        // parent, then which of its parameters fills each of the parent's.
        let parent = r.parent.map_or_else(String::new, |p| {
            let fills: Vec<String> = r.fills.iter().map(u8::to_string).collect();
            format!(" parent=w{} fills=[{}]", p.0, fills.join(","))
        });
        let presentationend = r.presentationend.map_or_else(String::new, |a| format!(" presentationend=a{}", a.0));
        let timing = r.timing.map_or_else(String::new, |tm| format!(" timing={}", timing_text(tm)));
        let surface = match r.surface {
            crate::flow::RouteSurface::Default => "",
            crate::flow::RouteSurface::Web => " surface=web",
        };
        writeln!(
            out,
            "stack_route {i} name=s{} path=s{} params={} component=c{} presentation={} detents={} swipe={swipe} props={}{parent}{presentationend}{timing}{surface}",
            r.name.0,
            r.path.0,
            rows(r.params),
            r.component.0,
            r.presentation.name(),
            rows(r.detents),
            rows(r.props)
        )?;
    }
    for (i, p) in t.path_params.iter().enumerate() {
        writeln!(out, "path_param {i} route=w{} name=s{}", p.route.0, p.name.0)?;
    }
    for (i, d) in t.detents.iter().enumerate() {
        write!(out, "detent {i} route=w{} detent={}", d.route.0, d.detent.name())?;
        if let Detent::Points(n) | Detent::Percent(n) = d.detent {
            out.write_str(" ")?;
            number(out, n)?;
        }
        out.write_str("\n")?;
    }
    for (i, r) in t.stack_props.iter().enumerate() {
        let fill = match r.fill {
            Fill::Value(c) => format!("value {}", code(c)),
            Fill::Action { action, leading } => format!("action a{} leading={}", action.0, rows(leading)),
        };
        writeln!(out, "stack_prop {i} route=w{} fill={fill}", r.route.0)?;
    }
    for (i, island) in t.islands.iter().enumerate() {
        write!(
            out,
            "island {i} component=c{} object=o{} control_kind={} appearance={} input_kind={} maxlength={}",
            island.component.0, island.object.0, island.control_kind, island.appearance, island.input_kind, island.maxlength
        )?;
        if island.autofocus {
            write!(out, " autofocus=true")?;
        }
        if island.autocomplete != 0 {
            write!(out, " autocomplete={}", island.autocomplete)?;
        }
        if island.return_key != 0 {
            write!(out, " return_key={}", island.return_key)?;
        }
        writeln!(out)?;
    }
    for (i, c) in t.swipe_controls.iter().enumerate() {
        let disabled = match c.disabled {
            SwipeDisabled::Never => "never".to_owned(),
            SwipeDisabled::Always => "always".to_owned(),
            SwipeDisabled::Bound(binding) => format!("b{}", binding.0),
        };
        writeln!(
            out,
            "swipe_control {i} component=c{} id=s{} object=o{} handler=h{} sides={} disabled={disabled}",
            c.component.0,
            c.id.0,
            c.object.0,
            c.handler.0,
            rows(c.sides)
        )?;
    }
    for (i, side) in t.swipe_sides.iter().enumerate() {
        writeln!(out, "swipe_side {i} control=x{} region=r{} arm={}", side.control.0, side.region.0, side.arm)?;
    }
    for (i, h) in t.handlers.iter().enumerate() {
        let does = does_text(h.does);
        writeln!(
            out,
            "handler {i} component=c{} object=o{} event=s{} values=t{} does={does} arguments={}",
            h.component.0,
            h.object.0,
            h.event.0,
            h.values.0,
            rows(h.arguments)
        )?;
    }
    for (i, g) in t.arguments.iter().enumerate() {
        writeln!(out, "argument {i} handler=h{} body={}", g.handler.0, code(g.body))?;
    }
    for (i, e) in t.entries.iter().enumerate() {
        let on = match e.on {
            On::Event(name) => format!("event(s{})", name.0),
            On::Becomes(fact) => format!("becomes(f{})", fact.0),
            On::BecomesNot(fact) => format!("becomes_not(f{})", fact.0),
            On::Api => "api".to_owned(),
            On::Rest(None) => "rest".to_owned(),
            On::Rest(Some(task)) => format!("rest(task{})", task.0),
        };
        let frequency = match e.frequency {
            Frequency::Always => "always".to_owned(),
            Frequency::Once => "once".to_owned(),
            Frequency::Every(ms) => format!("every({ms})"),
        };
        let wait_reads = if e.wait_reads.len > 0 {
            format!(" wait_reads={}", rows(e.wait_reads))
        } else {
            String::new()
        };
        let entry_surface = match e.entry_surface {
            crate::flow::EntrySurface::Web => " surface=web",
            crate::flow::EntrySurface::Client | crate::flow::EntrySurface::Server => "",
        };
        writeln!(
            out,
            "entry {i} starts={} on={on} if={} frequency={frequency} action=a{} exits={} within={} else={}{wait_reads}{entry_surface}",
            e.starts.name(),
            e.if_.map_or_else(|| "none".to_owned(), code),
            e.action.0,
            rows(e.exits),
            millis(e.within),
            action(e.else_)
        )?;
        if let Some(answers) = e.answers {
            let answer = answers.answer.map_or_else(|| "none".to_owned(), |ty| format!("t{}", ty.0));
            writeln!(out, "answers {i} send=s{} answer={answer}", answers.send.0)?;
        }
    }
    for (i, x) in t.exits.iter().enumerate() {
        writeln!(out, "exit {i} entry=e{} condition={}", x.entry.0, code(x.condition))?;
    }
    for (i, wr) in t.entry_wait_reads.iter().enumerate() {
        writeln!(out, "entry_wait_read {i} entry=e{} read=q{}", wr.entry.0, wr.read.0)?;
    }
    if let Some(g) = t.goal {
        writeln!(out, "goal event=s{} within_ms={}", g.event.0, g.within_ms)?;
    }
    for (i, x) in t.externs.iter().enumerate() {
        write!(
            out,
            "extern {i} name=s{} params=t{} place={}",
            x.name.0,
            x.params.0,
            x.place.name()
        )?;
        // Written only for a declaration with an answer type; a told one has
        // none.
        if let Some(answer) = x.answer {
            write!(out, " answer=t{}", answer.0)?;
        }
        // Written only for a source, so a plan with none keeps its name.
        if x.source {
            write!(out, " source=yes")?;
        }
        // Written only when the app does not answer it, so a plan whose
        // rows the app answers keeps its name.
        match x.by {
            AnsweredBy::App => {}
            AnsweredBy::Steps => write!(out, " by=steps")?,
            AnsweredBy::Library(path) => write!(out, " by=library s{}", path.0)?,
        }
        writeln!(out)?;
    }
    for (i, m) in t.mutations.iter().enumerate() {
        write!(
            out,
            "mutation {i} name=s{} type=t{} mode={} then={}",
            m.name.0,
            m.ty.0,
            m.mode.name(),
            action(m.then)
        )?;
        // Written only for a mutation that refreshes reads, so a plan with
        // none keeps its name.
        if m.refreshes.len > 0 {
            write!(out, " refreshes={}", rows(m.refreshes))?;
        }
        writeln!(out)?;
    }
    for (i, r) in t.refreshes.iter().enumerate() {
        writeln!(out, "refresh {i} mutation=m{} read=q{}", r.mutation.0, r.read.0)?;
    }
    for (i, r) in t.reads.iter().enumerate() {
        write!(
            out,
            "read {i} name=s{} source=x{} arguments={} when={} position={}",
            r.name.0,
            r.source.0,
            code(r.arguments),
            r.when.map_or_else(|| "none".to_owned(), code),
            r.position
        )?;
        // Written only for a transient read, so a plan with none keeps its
        // name.
        if r.transient {
            write!(out, " transient=yes")?;
        }
        // Written only for a read that says its own answer type, so a plan
        // with none keeps its name.
        if let Some(answer) = r.answer {
            write!(out, " answer=t{}", answer.0)?;
        }
        writeln!(out)?;
    }
    for (i, p) in t.prepared.iter().enumerate() {
        writeln!(out, "prepare {i} read=q{}", p.read.0)?;
    }
    for (i, r) in t.resources.iter().enumerate() {
        writeln!(
            out,
            "resource {i} name=s{} type=t{} from={} host_sets={} holder={}",
            r.name.0,
            r.ty.0,
            r.from.name(),
            if r.host_sets { "yes" } else { "no" },
            if r.holder { "yes" } else { "no" }
        )?;
    }
    for (i, f) in t.facts.iter().enumerate() {
        write!(
            out,
            "fact {i} name=s{} type=t{} start=d{} holder={}",
            f.name.0,
            f.ty.0,
            f.start.0,
            if f.holder { "yes" } else { "no" }
        )?;
        // Written only for a fact that answers a call, so a plan with none
        // keeps its name.
        if let Some(call) = f.call {
            write!(
                out,
                " call=s{}.s{} params=t{} arguments={}",
                call.library.0,
                call.function.0,
                call.params.0,
                rows(call.arguments)
            )?;
        }
        writeln!(out)?;
    }
    for (i, k) in t.tasks.iter().enumerate() {
        let schedule = match k.schedule {
            Schedule::After(ms) => format!("after={ms}"),
            Schedule::AfterMoment(c) => format!("moment={}", code(c)),
            Schedule::Every(ms) => format!("every={ms}"),
            Schedule::Change => "change".to_owned(),
        };
        write!(
            out,
            "task {i} name=s{} when={} key={} {schedule} action=a{}",
            k.name.0,
            code(k.when),
            k.key.map_or_else(|| "none".to_owned(), code),
            k.action.0
        )?;
        // Written only for a task marked her phone's, so a plan with none
        // keeps its name.
        if k.phone {
            write!(out, " phone=yes")?;
        }
        // Written only for a task that can start a record, likewise.
        if let Some(entry) = k.starts {
            write!(out, " starts=e{}", entry.0)?;
        }
        // Written only for a task with a waiting condition, likewise: a
        // standing task writes none.
        if let Some(waits) = k.waits {
            write!(out, " waits={}", code(waits))?;
        }
        writeln!(out)?;
    }
    for (i, h) in t.hearings.iter().enumerate() {
        write!(out, "hearing {i} event=")?;
        quote(out, &h.event)?;
        write!(out, " values=[")?;
        for (j, v) in h.values.iter().enumerate() {
            if j > 0 {
                out.write_char(' ')?;
            }
            quote(out, v)?;
        }
        writeln!(out, "]")?;
    }
    for (i, a) in t.assets.iter().enumerate() {
        write!(out, "asset {i} ")?;
        match a {
            crate::scene::SceneAsset::PlatformFont { italic } => {
                writeln!(out, "platform_font italic={}", if *italic { "yes" } else { "no" })?;
            }
            crate::scene::SceneAsset::Font { path } => {
                out.write_str("font ")?;
                quote(out, path)?;
                out.write_char('\n')?;
            }
            crate::scene::SceneAsset::Picture { path, width, height } => {
                out.write_str("picture ")?;
                quote(out, path)?;
                writeln!(out, " {width}x{height}")?;
            }
            crate::scene::SceneAsset::Video { path, width, height } => {
                out.write_str("video ")?;
                quote(out, path)?;
                writeln!(out, " {width}x{height}")?;
            }
            crate::scene::SceneAsset::Script { path } => {
                out.write_str("script ")?;
                quote(out, path)?;
                out.write_char('\n')?;
            }
            crate::scene::SceneAsset::Shader { path } => {
                out.write_str("shader ")?;
                quote(out, path)?;
                out.write_char('\n')?;
            }
            crate::scene::SceneAsset::Model3d { path } => {
                out.write_str("model3d ")?;
                quote(out, path)?;
                out.write_char('\n')?;
            }
            crate::scene::SceneAsset::Audio { path } => {
                out.write_str("audio ")?;
                quote(out, path)?;
                out.write_char('\n')?;
            }
        }
    }
    for (i, tr) in t.transitions.iter().enumerate() {
        writeln!(out, "transition {i} component=c{} timing={}", tr.component.0, timing_text(tr.timing))?;
    }
    for (i, se) in t.shared_elements.iter().enumerate() {
        let target = match se.target {
            crate::scene::SharedElementTarget::Element(e) => format!("e{}", e.0),
            crate::scene::SharedElementTarget::Use(a) => format!("a{}", a.0),
        };
        let key = match se.key {
            crate::scene::SharedElementKey::Static(s) => format!("s{}", s.0),
            crate::scene::SharedElementKey::Binding(b) => format!("b{}", b.0),
        };
        let size_mode = match se.size_mode {
            crate::scene::FlightSizeMode::Scale => "scale",
            crate::scene::FlightSizeMode::Layout => "layout",
        };
        write!(
            out,
            "shared_element {i} component=c{} target={target} key={key} size={size_mode} solid={}",
            se.component.0, se.solid
        )?;
        if let Some(corners) = se.plain_corners {
            out.write_str(" corners=(")?;
            for (idx, c) in corners.iter().enumerate() {
                if idx > 0 {
                    out.write_char(',')?;
                }
                number(out, f64::from(*c))?;
            }
            out.write_char(')')?;
        }
        if let Some(pose) = se.rest_pose {
            out.write_str(" pose=(")?;
            for (idx, v) in pose.iter().flatten().enumerate() {
                if idx > 0 {
                    out.write_char(',')?;
                }
                number(out, f64::from(*v))?;
            }
            out.write_char(')')?;
        }
        if let Some(comp) = se.transferable {
            write!(out, " transferable=c{}", comp.0)?;
        }
        out.write_char('\n')?;
    }
    for (i, instr) in t.code.iter().enumerate() {
        write!(out, "code {i} ")?;
        instruction(out, *instr)?;
        out.write_char('\n')?;
    }
    Ok(())
}

fn millis(ms: Option<i64>) -> String {
    ms.map_or_else(|| "none".to_owned(), |ms| ms.to_string())
}

fn action(a: Option<ActionId>) -> String {
    a.map_or_else(|| "none".to_owned(), |a| format!("a{}", a.0))
}

fn does_text(does: Does) -> String {
    match does {
        Does::Action(n) => format!("action {n}"),
        Does::Prop(n) => format!("prop {n}"),
    }
}

fn rows<I>(r: Rows<I>) -> String {
    format!("{}+{}", r.start, r.len)
}

fn code(c: Code) -> String {
    format!("{}+{}/{}", c.start, c.len, c.locals)
}

/// A number in Rust's shortest form that reads back as the same number, with
/// its bits, so `-0` and `0` differ in the dump although they compare equal.
fn number(out: &mut impl Write, n: f64) -> fmt::Result {
    write!(out, "{n:?}#{:016x}", n.to_bits())
}

/// A text in quotes on one line, as the dump writes it: a quote and a
/// backslash escaped, a control character as its code.
pub fn write_text(out: &mut impl Write, s: &str) -> fmt::Result {
    quote(out, s)
}

/// A value on one line, as the dump writes it. A number is its shortest
/// readable form and its 16 hex digit bit pattern.
pub fn write_value(out: &mut impl Write, v: &Value) -> fmt::Result {
    value(out, v)
}

fn quote(out: &mut impl Write, s: &str) -> fmt::Result {
    out.write_char('"')?;
    for c in s.chars() {
        match c {
            '"' => out.write_str("\\\"")?,
            '\\' => out.write_str("\\\\")?,
            c if (c as u32) < 0x20 || c == '\u{7f}' => write!(out, "\\u{{{:x}}}", c as u32)?,
            c => out.write_char(c)?,
        }
    }
    out.write_char('"')?;
    Ok(())
}

/// A value on one line. Iterative, so any value is safe to dump.
fn value(out: &mut impl Write, v: &Value) -> fmt::Result {
    enum Piece<'a> {
        Value(&'a Value),
        Text(&'static str),
    }
    let mut pending = vec![Piece::Value(v)];
    while let Some(piece) = pending.pop() {
        let v = match piece {
            Piece::Text(text) => {
                out.write_str(text)?;
                continue;
            }
            Piece::Value(v) => v,
        };
        match v {
            Value::Number(n) => number(out, n.get())?,
            Value::Bool(b) => write!(out, "{b}")?,
            Value::Text(s) => quote(out, s)?,
            Value::None => out.write_str("none")?,
            Value::Some(inner) => {
                out.write_str("some(")?;
                pending.push(Piece::Text(")"));
                pending.push(Piece::Value(inner));
            }
            Value::Record(items) | Value::List(items) => {
                let (open, close) = if matches!(v, Value::Record(_)) { ("{", "}") } else { ("[", "]") };
                out.write_str(open)?;
                pending.push(Piece::Text(close));
                for (i, item) in items.iter().enumerate().rev() {
                    pending.push(Piece::Value(item));
                    if i > 0 {
                        pending.push(Piece::Text(", "));
                    }
                }
            }
            Value::Duration(ms) => write!(out, "duration({ms})")?,
            Value::Moment(ms) => write!(out, "moment({ms})")?,
        }
    }
    Ok(())
}

fn instruction(out: &mut impl Write, instr: Instr) -> fmt::Result {
    match instr {
        Instr::Number(n) => {
            out.write_str("number ")?;
            number(out, n)
        }
        Instr::Bool(b) => write!(out, "boolean {b}"),
        Instr::Text(s) => write!(out, "text s{}", s.0),
        Instr::None => write!(out, "none"),
        Instr::Duration(ms) => write!(out, "duration {ms}"),
        Instr::Moment(ms) => write!(out, "moment {ms}"),
        Instr::Const(d) => write!(out, "const d{}", d.0),
        Instr::Some => write!(out, "some"),
        Instr::Record(n) => write!(out, "record {n}"),
        Instr::List(n) => write!(out, "list {n}"),
        Instr::Slot(s) => write!(out, "slot v{}", s.0),
        Instr::Derive(d) => write!(out, "derive r{}", d.0),
        Instr::Param(p) => write!(out, "param {p}"),
        Instr::Own(n) => write!(out, "own {n}"),
        Instr::Prop(n) => write!(out, "prop {n}"),
        Instr::Local(l) => write!(out, "local {l}"),
        Instr::SetLocal(l) => write!(out, "set_local {l}"),
        Instr::Field(i) => write!(out, "field {i}"),
        Instr::Valid(ty) => write!(out, "valid t{}", ty.0),
        Instr::Problem(field) => write!(out, "problem field={}", field.0),
        Instr::Item => write!(out, "item"),
        Instr::Add => write!(out, "add"),
        Instr::Subtract => write!(out, "subtract"),
        Instr::Multiply => write!(out, "multiply"),
        Instr::Divide => write!(out, "divide"),
        Instr::Remainder => write!(out, "remainder"),
        Instr::Negate => write!(out, "negate"),
        Instr::Equal => write!(out, "equal"),
        Instr::NotEqual => write!(out, "not_equal"),
        Instr::Less => write!(out, "less"),
        Instr::LessOrEqual => write!(out, "less_or_equal"),
        Instr::Greater => write!(out, "greater"),
        Instr::GreaterOrEqual => write!(out, "greater_or_equal"),
        Instr::Not => write!(out, "not"),
        Instr::Concat => write!(out, "concat"),
        Instr::Jump(t) => write!(out, "jump {t}"),
        Instr::JumpIfFalse(t) => write!(out, "jump_if_false {t}"),
        Instr::JumpIfNone(t) => write!(out, "jump_if_none {t}"),
        Instr::Unwrap => write!(out, "unwrap"),
        Instr::Return => write!(out, "return"),
        Instr::Map { item, len } => write!(out, "map local={item} len={len}"),
        Instr::Filter { item, len } => write!(out, "filter local={item} len={len}"),
        Instr::EndRegion => write!(out, "end_region"),
        Instr::Call(n) => match Builtin::from_number(n) {
            Some(builtin) => write!(out, "call {n} {}", builtin.name()),
            None => write!(out, "call {n}"),
        },
        Instr::StoreSlot(s) => write!(out, "store_slot v{}", s.0),
        Instr::StoreOwn(n) => write!(out, "store_own {n}"),
        Instr::CallProp(n) => write!(out, "call_prop {n}"),
        Instr::Fire { object, trigger } => write!(out, "fire o{} s{}", object.0, trigger.0),
        Instr::Haptic { has_intensity: true } => write!(out, "haptic intensity"),
        Instr::Haptic { has_intensity: false } => write!(out, "haptic"),
        Instr::Go { route, replace } => write!(out, "go p{} replace={replace}", route.0),
        Instr::Router(RouterOp::Path { route, count }) => write!(out, "path w{} {count}", route.0),
        Instr::Router(RouterOp::EntryParam(n)) => write!(out, "entry_param {n}"),
        Instr::Router(RouterOp::Query(s)) => write!(out, "router_query s{}", s.0),
        Instr::Router(op) => out.write_str(op.name()),
        Instr::Back => write!(out, "back"),
        Instr::Dismiss => write!(out, "dismiss"),
        Instr::Exit => write!(out, "exit"),
        Instr::Answer => write!(out, "answer"),
        Instr::Send(x) => write!(out, "send x{}", x.0),
        Instr::SendInto { ext, mutation } => write!(out, "send_into x{} m{}", ext.0, mutation.0),
        Instr::ClearMutation(m) => write!(out, "clear_mutation m{}", m.0),
        Instr::Mutation(m) => write!(out, "mutation m{}", m.0),
        Instr::MutationPending(m) => write!(out, "mutation_pending m{}", m.0),
        Instr::MutationFailed(m) => write!(out, "mutation_failed m{}", m.0),
        Instr::MutationFailure { mutation, ty } => write!(out, "mutation_failure m{} t{}", mutation.0, ty.0),
        Instr::Refresh(r) => write!(out, "refresh q{}", r.0),
        Instr::ReadValue(r) => write!(out, "read q{}", r.0),
        Instr::ReadPending(r) => write!(out, "read_pending q{}", r.0),
        Instr::ReadFailed(r) => write!(out, "read_failed q{}", r.0),
        Instr::ReadFailure { read, ty } => write!(out, "read_failure q{} t{}", read.0, ty.0),
        Instr::ReadCurrent(r) => write!(out, "read_current q{}", r.0),
        Instr::Now => write!(out, "now"),
        Instr::Here => write!(out, "here"),
        Instr::Clear => write!(out, "clear"),
        Instr::Resource(r) => write!(out, "resource u{}", r.0),
        Instr::ResourceState { resource, ty } => write!(out, "resource_state u{} t{}", resource.0, ty.0),
        Instr::Fact(f) => write!(out, "fact f{}", f.0),
        Instr::Since => write!(out, "since"),
        Instr::SinceFact(of) => match of {
            FactRef::Here => write!(out, "since_fact here"),
            FactRef::Clear => write!(out, "since_fact clear"),
            FactRef::Host(f) => write!(out, "since_fact f{}", f.0),
            FactRef::Derive(d) => write!(out, "since_fact r{}", d.0),
        },
        Instr::Env(field) => write!(out, "env {field}"),
    }
}

/// A seat, or none.
fn seat_text(seat: Option<Seat>) -> String {
    match seat {
        None => "none".to_owned(),
        Some(Seat { after, order }) => {
            let after = after.map_or_else(|| "none".to_owned(), |o| format!("o{}", o.0));
            format!("after:{after},order:{order}")
        }
    }
}

/// An element's constant. A number is written as [`number`] writes one,
/// with the bits of the `f32` the plan holds, so `-0` and `0` differ here
/// as they do in the bytes.
fn engine_value_text(value: &EngineValue) -> String {
    match value {
        EngineValue::Number(n) => format!("number {n:?}#{:08x}", n.to_bits()),
        EngineValue::Unsigned(n) => format!("unsigned {n}"),
        EngineValue::Bool(b) => format!("bool {b}"),
        EngineValue::Color(c) => format!("color {c:#010x}"),
        EngineValue::Text(s) => format!("text s{}", s.0),
        EngineValue::Bytes(bytes) => {
            let mut hex = String::with_capacity(bytes.len().saturating_mul(2));
            for byte in bytes {
                let _ = write!(hex, "{byte:02x}");
            }
            format!("bytes {hex}")
        }
        EngineValue::Object(p) => format!("object {p}"),
        EngineValue::Asset(s) => format!("asset s{}", s.0),
    }
}

/// A value kind by the name of its case, with what it carries.
fn value_kind_text(kind: ValueKind) -> String {
    let measure = |m: Measure| format!("side:{},floor:{}", m.side, m.floor);
    match kind {
        ValueKind::Number => "number".to_owned(),
        ValueKind::Size => "size".to_owned(),
        ValueKind::Fraction => "fraction".to_owned(),
        ValueKind::Unsigned => "unsigned".to_owned(),
        ValueKind::Bool => "bool".to_owned(),
        ValueKind::Color => "color".to_owned(),
        ValueKind::Faded => "faded".to_owned(),
        ValueKind::Text => "text".to_owned(),
        ValueKind::TextRole => "text_role".to_owned(),
        ValueKind::Role => "role".to_owned(),
        ValueKind::Enablable => "enablable".to_owned(),
        ValueKind::CheckState => "check_state".to_owned(),
        ValueKind::FocusFlags => "focus_flags".to_owned(),
        ValueKind::PlatformOpacity => "platform_opacity".to_owned(),
        ValueKind::PlatformDisplay => "platform_display".to_owned(),
        ValueKind::Weight => "weight".to_owned(),
        ValueKind::LineHeight => "line_height".to_owned(),
        ValueKind::Share => "share".to_owned(),
        ValueKind::SizeKind => "size_kind".to_owned(),
        ValueKind::BasisKind => "basis_kind".to_owned(),
        ValueKind::FlexShrink => "flex_shrink".to_owned(),
        ValueKind::FlexBasisLength => "flex_basis_length".to_owned(),
        ValueKind::LimitKind => "limit_kind".to_owned(),
        ValueKind::InsetKind => "inset_kind".to_owned(),
        ValueKind::Points(m) => format!("points {}", measure(m)),
        ValueKind::Percent(m) => format!("percent {}", measure(m)),
        ValueKind::Keyword(words) => format!(
            "keyword {}",
            match words {
                Keywords::Direction => "direction",
                Keywords::Justify => "justify",
                Keywords::Align => "align",
                Keywords::AlignSelf => "align_self",
                Keywords::TextAlign => "text_align",
                Keywords::Visibility => "visibility",
                Keywords::BorderStyle => "border_style",
                Keywords::Overflow => "overflow",
                Keywords::TextDecoration => "text_decoration",
                Keywords::TextOverflow => "text_overflow",
                Keywords::WhiteSpaceWrap => "white_space_wrap",
                Keywords::WhiteSpace => "white_space",
                Keywords::TextTransform => "text_transform",
            }
        ),
        ValueKind::Face(table) => format!("face {table}"),
        ValueKind::GradientStop { stop, after } => format!("gradient_stop stop:{stop},after:{after}"),
        ValueKind::Shadow(part) => format!(
            "shadow {}",
            match part {
                crate::property::ShadowPart::Color => "color",
                crate::property::ShadowPart::OffsetX => "offset_x",
                crate::property::ShadowPart::OffsetY => "offset_y",
                crate::property::ShadowPart::Blur => "blur",
                crate::property::ShadowPart::Spread => "spread",
            }
        ),
        ValueKind::Filter(part) => format!(
            "filter {}",
            match part {
                crate::property::FilterPart::Blur => "blur",
                crate::property::FilterPart::Brightness => "brightness",
                crate::property::FilterPart::Contrast => "contrast",
                crate::property::FilterPart::Saturate => "saturate",
                crate::property::FilterPart::Grayscale => "grayscale",
                crate::property::FilterPart::HueRotate => "hue_rotate",
                crate::property::FilterPart::Sepia => "sepia",
                crate::property::FilterPart::Invert => "invert",
                crate::property::FilterPart::DropShadowOffsetX => "drop_shadow_offset_x",
                crate::property::FilterPart::DropShadowOffsetY => "drop_shadow_offset_y",
                crate::property::FilterPart::DropShadowBlur => "drop_shadow_blur",
                crate::property::FilterPart::DropShadowColor => "drop_shadow_color",
                crate::property::FilterPart::BackdropBlur => "backdrop_blur",
                crate::property::FilterPart::BackdropBrightness => "backdrop_brightness",
                crate::property::FilterPart::BackdropContrast => "backdrop_contrast",
                crate::property::FilterPart::BackdropSaturate => "backdrop_saturate",
            }
        ),
        ValueKind::ImageAsset => "image_asset".to_owned(),
        ValueKind::VideoAsset => "video_asset".to_owned(),
        ValueKind::PlaybackRate => "playback_rate".to_owned(),
        ValueKind::FlightKey => "flight_key".to_owned(),
    }
}

fn timing_half_text(half: crate::scene::TimingHalf) -> String {
    match half.curve {
        crate::scene::TimingCurve::CubicBezier([x1, y1, x2, y2]) => {
            format!("{}ms:cubic({x1},{y1},{x2},{y2})", half.duration_ms)
        }
        crate::scene::TimingCurve::SpringBounce { duration_ms, bounce } => {
            format!("{duration_ms}ms:spring({bounce})")
        }
        crate::scene::TimingCurve::SpringPhysics { stiffness, damping, mass } => {
            format!("{}ms:spring({stiffness},{damping},{mass})", half.duration_ms)
        }
    }
}

fn timing_text(timing: crate::scene::PresentationTiming) -> String {
    format!("{}/{}", timing_half_text(timing.enter), timing_half_text(timing.exit))
}
