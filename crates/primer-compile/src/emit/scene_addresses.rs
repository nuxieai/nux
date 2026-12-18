//! Internal legacy address types used only by standalone `.nuxrec` recording
//! artboards and compiler scene-file tests (`compile_with_scene_components_in_file`).
//! Product Experiences emit command-built `plan.bin` tables alone and never
//! serialize or read these types.

use core::cmp::Ordering;

use primer_plan::property::look::{self, Weighed, nearest};
use primer_plan::property::words;
use primer_plan::property::{ValueKind, Written};
use primer_plan::{ComponentId, FadeHalves, HandlerId, MoveStep, ObjectId, RegionId, StrId, Value};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Addresses {
    pub(crate) components: Vec<ComponentAddresses>,
    pub(crate) page: Option<PageAddress>,
}

impl Addresses {
    pub fn new(mut components: Vec<ComponentAddresses>) -> Option<Addresses> {
        keyed(&mut components, |a, b| a.component.cmp(&b.component))?;
        Some(Addresses { components, page: None })
    }

    pub fn with_page(self, page: PageAddress) -> Addresses {
        Addresses { page: Some(page), ..self }
    }

    pub fn components(&self) -> &[ComponentAddresses] {
        &self.components
    }

    pub fn component(&self, component: ComponentId) -> Option<&ComponentAddresses> {
        found(&self.components, &component, |one| one.component)
    }

    pub fn page(&self) -> Option<&PageAddress> {
        self.page.as_ref()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PageAddress {
    pub artboard: u32,
    pub global: u32,
    pub list: u32,
    pub width: Target,
    pub height: Target,
    pub(crate) rows: Vec<u32>,
}

impl PageAddress {
    pub fn new(artboard: u32, global: u32, list: u32, width: Target, height: Target, rows: Vec<u32>) -> PageAddress {
        PageAddress { artboard, global, list, width, height, rows }
    }

    pub fn rows(&self) -> &[u32] {
        &self.rows
    }

    pub fn declares(&self, artboard: u32) -> bool {
        self.rows.contains(&artboard)
    }

    pub fn list_name(&self) -> &'static str {
        PAGE_ROWS
    }
}

pub fn keyed<T>(items: &mut [T], order: impl Fn(&T, &T) -> Ordering) -> Option<()> {
    items.sort_by(&order);
    in_order(items, order).then_some(())
}

fn in_order<T>(items: &[T], order: impl Fn(&T, &T) -> Ordering) -> bool {
    items.windows(2).all(|pair| matches!(pair, [a, b] if order(a, b) == Ordering::Less))
}

pub fn found<'t, T, K: Ord>(items: &'t [T], wanted: &K, key: impl Fn(&T) -> K) -> Option<&'t T> {
    let at = items.binary_search_by(|one| key(one).cmp(wanted)).ok()?;
    items.get(at)
}

pub const PAGE_ROWS: &str = "rows";
pub const ARTBOARD_RECORD: u32 = 1;

#[derive(Debug, Clone, PartialEq)]
pub struct ComponentAddresses {
    pub component: ComponentId,
    pub artboard: u32,
    pub global: u32,
    pub(crate) objects: Vec<ObjectAddress>,
    pub(crate) properties: Vec<PropertyAddress>,
    pub(crate) handlers: Vec<HandlerAddress>,
    pub(crate) arms: Vec<ArmAddress>,
    pub(crate) hosts: Vec<HostAddress>,
    pub(crate) fits: Vec<Fit>,
    pub(crate) lent: Vec<Lent>,
    pub(crate) inside: Vec<(u32, u32)>,
    pub(crate) fields: Vec<FieldAddress>,
    pub(crate) faces: Vec<FaceTable>,
    pub(crate) fade: Option<FadeHalves>,
    pub(crate) steps: Vec<MoveStep>,
    pub(crate) inputs: Vec<MachineInput>,
    pub(crate) nested: Vec<NestedInput>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineInput {
    pub input: StrId,
    pub name: String,
    pub index: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NestedInput {
    pub host: u32,
    pub index: u32,
    pub target: Target,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FaceTable {
    pub slots: Vec<FaceSlot>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceSlot {
    pub weights: (f64, f64),
    pub italic: bool,
    pub asset: u32,
}

impl Weighed for FaceSlot {
    fn weights(&self) -> (f64, f64) {
        self.weights
    }

    fn italic(&self) -> bool {
        self.italic
    }
}

impl ComponentAddresses {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        component: ComponentId,
        artboard: u32,
        global: u32,
        mut objects: Vec<ObjectAddress>,
        mut properties: Vec<PropertyAddress>,
        mut handlers: Vec<HandlerAddress>,
        mut arms: Vec<ArmAddress>,
        mut hosts: Vec<HostAddress>,
    ) -> Option<ComponentAddresses> {
        keyed(&mut objects, |a, b| a.object.cmp(&b.object))?;
        keyed(&mut properties, |a, b| (a.object, a.key).cmp(&(b.object, b.key)))?;
        keyed(&mut handlers, |a, b| (a.listener_target, a.event.as_str()).cmp(&(b.listener_target, b.event.as_str())))?;
        keyed(&mut arms, |a, b| (a.region, a.arm).cmp(&(b.region, b.arm)))?;
        keyed(&mut hosts, |a, b| a.host.cmp(&b.host))?;
        keyed(&mut hosts, |a, b| (a.region, a.arm).cmp(&(b.region, b.arm)))?;
        Some(ComponentAddresses {
            component,
            artboard,
            global,
            objects,
            properties,
            handlers,
            arms,
            hosts,
            fits: Vec::new(),
            lent: Vec::new(),
            inside: Vec::new(),
            fields: Vec::new(),
            faces: Vec::new(),
            fade: None,
            steps: Vec::new(),
            inputs: Vec::new(),
            nested: Vec::new(),
        })
    }

    pub fn with_inputs(self, mut inputs: Vec<MachineInput>) -> Option<ComponentAddresses> {
        let mut places: Vec<u32> = inputs.iter().map(|one| one.index).collect();
        keyed(&mut places, Ord::cmp)?;
        keyed(&mut inputs, |a, b| a.input.cmp(&b.input))?;
        Some(ComponentAddresses { inputs, ..self })
    }

    pub fn with_nested(self, mut nested: Vec<NestedInput>) -> Option<ComponentAddresses> {
        keyed(&mut nested, |a, b| (a.host, a.index).cmp(&(b.host, b.index)))?;
        Some(ComponentAddresses { nested, ..self })
    }

    pub fn input(&self, input: StrId) -> Option<&MachineInput> {
        found(&self.inputs, &input, |one| one.input)
    }

    pub fn inputs(&self) -> &[MachineInput] {
        &self.inputs
    }

    pub fn nested_input(&self, host: u32, index: u32) -> Option<&NestedInput> {
        found(&self.nested, &(host, index), |one| (one.host, one.index))
    }

    pub fn nested(&self) -> &[NestedInput] {
        &self.nested
    }

    pub fn with_fits(self, fits: Vec<Fit>) -> ComponentAddresses {
        ComponentAddresses { fits, ..self }
    }

    pub fn set_faces(&mut self, faces: Vec<FaceTable>) {
        self.faces = faces;
    }

    pub fn with_fade(self, fade: Option<FadeHalves>) -> ComponentAddresses {
        ComponentAddresses { fade, ..self }
    }

    pub fn fade(&self) -> Option<FadeHalves> {
        self.fade
    }

    pub fn with_steps(self, mut steps: Vec<MoveStep>) -> Option<ComponentAddresses> {
        keyed(&mut steps, |a, b| a.beneath.cmp(&b.beneath))?;
        Some(ComponentAddresses { steps, ..self })
    }

    pub fn steps(&self) -> &[MoveStep] {
        &self.steps
    }

    pub fn step_over(&self, beneath: ComponentId) -> Option<&MoveStep> {
        found(&self.steps, &beneath, |step| step.beneath)
    }

    pub fn with_lent(self, mut lent: Vec<Lent>) -> Option<ComponentAddresses> {
        keyed(&mut lent, |a, b| (a.host, a.from, a.property).cmp(&(b.host, b.from, b.property)))?;
        Some(ComponentAddresses { lent, ..self })
    }

    pub fn with_inside(self, mut inside: Vec<(u32, u32)>) -> Option<ComponentAddresses> {
        keyed(&mut inside, Ord::cmp)?;
        Some(ComponentAddresses { inside, ..self })
    }

    pub fn with_fields(self, mut fields: Vec<FieldAddress>) -> Option<ComponentAddresses> {
        keyed(&mut fields, |a, b| a.object.cmp(&b.object))?;
        Some(ComponentAddresses { fields, ..self })
    }

    pub fn inside(&self, side: u32, local_id: u32) -> bool {
        side == local_id || self.inside.binary_search(&(side, local_id)).is_ok()
    }

    pub fn fits(&self) -> &[Fit] {
        &self.fits
    }

    pub fn lent(&self, host: u32, from: u32, property: u16) -> Option<&Lent> {
        found(&self.lent, &(host, from, property), |one| (one.host, one.from, one.property))
    }

    pub fn objects(&self) -> &[ObjectAddress] {
        &self.objects
    }

    pub fn properties(&self) -> &[PropertyAddress] {
        &self.properties
    }

    pub fn handlers(&self) -> &[HandlerAddress] {
        &self.handlers
    }

    pub fn arms(&self) -> &[ArmAddress] {
        &self.arms
    }

    pub fn hosts(&self) -> &[HostAddress] {
        &self.hosts
    }

    pub fn object(&self, object: ObjectId) -> Option<u32> {
        found(&self.objects, &object, |one| one.object).map(|one| one.local_id)
    }

    pub fn fields(&self) -> &[FieldAddress] {
        &self.fields
    }

    pub fn field(&self, object: ObjectId) -> Option<&FieldAddress> {
        found(&self.fields, &object, |one| one.object)
    }

    pub fn field_at(&self, local_id: u32) -> Option<&FieldAddress> {
        self.fields.iter().find(|one| one.field == local_id)
    }

    pub fn written(&self, kind: ValueKind, value: &Value) -> Option<Written> {
        let ValueKind::Face(table) = kind else { return kind.written(value) };
        let table = self.faces.get(usize::try_from(table).ok()?)?;
        let Value::Text(face) = value else { return None };
        let (weight, slant) = face.split_once(' ')?;
        let weight = look::weight_written(&Value::text(weight))?;
        let at = nearest(&table.slots, weight, slant == words::ITALIC)?;
        table.slots.get(at).map(|slot| Written::Unsigned(slot.asset))
    }

    pub fn property(&self, object: ObjectId, key: StrId) -> Option<&PropertyAddress> {
        found(&self.properties, &(object, key), |one| (one.object, one.key))
    }

    pub fn handler(&self, listener_target: u32, event: &str) -> Option<HandlerId> {
        let at = self.handlers.binary_search_by(|one| (one.listener_target, one.event.as_str()).cmp(&(listener_target, event))).ok()?;
        self.handlers.get(at).map(|one| one.handler)
    }

    pub fn arm(&self, region: RegionId, arm: u32) -> Option<&ArmAddress> {
        found(&self.arms, &(region, arm), |one| (one.region, one.arm))
    }

    pub fn host(&self, region: RegionId, arm: u32) -> Option<&HostAddress> {
        found(&self.hosts, &(region, arm), |one| (one.region, one.arm))
    }

    pub fn hosted(&self, host: u32) -> Option<&HostAddress> {
        self.hosts.iter().find(|one| one.host == host)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostAddress {
    pub region: RegionId,
    pub arm: u32,
    pub host: u32,
    pub component: ComponentId,
    pub rows: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    pub target: Target,
    pub value: Written,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lent {
    pub host: u32,
    pub from: u32,
    pub property: u16,
    pub to: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldAddress {
    pub object: ObjectId,
    pub field: u32,
    pub placeholder: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectAddress {
    pub object: ObjectId,
    pub local_id: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PropertyAddress {
    pub object: ObjectId,
    pub key: StrId,
    pub targets: Vec<Target>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub local_id: u32,
    pub property: u16,
    pub kind: ValueKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandlerAddress {
    pub handler: HandlerId,
    pub listener_target: u32,
    pub event: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmAddress {
    pub region: RegionId,
    pub arm: u32,
    pub display: Target,
    pub hidden: u32,
    pub shown: u32,
    pub reset: u32,
}
