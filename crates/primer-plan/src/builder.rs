//! A small builder that assembles a plan's tables in tests.
//!
//! It is scaffolding, not a language: it numbers rows, interns strings, and
//! lets a body be written as a sequence of instructions with labels in place
//! of jump offsets. What it builds is a draft, checked by [`crate::Plan::load`]
//! like any other.

use std::collections::{HashMap, HashSet};

use crate::flow::{
    AnchorRow, Answers, ArgumentRow, ArmPropFill, ArmPropRow, ArmRow, BindingRow, ComponentActionRow, ComponentRow, Does,
    EngineEventRow,
    EntryRow, EntrySurface, EntryWaitReadRow, EventArgumentRow, ExitAnimationRow, ExitObjectRow, ExitRow, ExitTargetRow, Fill, Frequency, HandedRow, HandlerRow, InputRow, On, OverlayPlacement, OverlayRow, OwnSlotRow, PlanGoal,
    Detent, DetentRow, PathParamRow, Presentation, PropRow, PropType, RegionKind, RegionRow, RoutePropRow, RouteRow, RouteSurface, Router,
    IslandRow, ObjectArmRow, Shows, SlotFill, StackPropRow, StackRouteRow, Swipe, SwipeControlRow, SwipeDisabled, SwipeSideRow, When, DISABLED_KEY,
    ArmRoute, BindingTargetRow, ConstantRow, ElementAt, ElementObjectRow, ElementRow, EngineValue, FaceRow, FaceSlotRow, Seat, SiteConstantRow, SiteTargetRow, FollowPartRow, FollowRef, FollowRow, FollowTargetRow,
    MotionInputRow, MotionPartRow, MotionRow, MotionTarget, MotionTargetRow, MotionTriggerRow,
};
use crate::ids::{
    ActionId, ArgumentId, ArmId, ArmPropId, BindingId, ComponentActionId, ComponentId, DataId, DeriveId, EngineEventId,
    EntryId, EnumValueId, EventArgumentId, ExitConstantId, ExitId, ExitObjectId, ExitTargetId, ExternId, FactId, FeatureId, FieldId, HandedId, HandlerId,
    InputId,
    MutationId, ObjectId, OwnSlotId, PreparedId, PropId, ReadId, RegionId, ResourceId, RouteId, RoutePropId, RowId, Rows, SlotId,
    StackPropId, StackRouteId, StrId, SwipeControlId, SwipeSideId, TaskId, TypeId, VariantFieldId, VariantId, WriteId, ElementId, FollowId, MotionId,
};
use crate::instr::{Builtin, Code, EnvField, Instr, RouterOp};
use crate::known::{FactCall, FactRef, FactRow, ResourceRow, Schedule, TaskRow};
use crate::load::MACHINE_LEVEL;
use crate::tables::{
    ActionRow, AnsweredBy, DeriveRow, EnumValueRow, ExternRow, FAILURE_CODES, FeatureRow, FieldRow, Header, Home, Mode, MutationRow,
    Place, PlanKind, PreparedRow, ReadRetry, ReadRow, RefreshRow, RuleKind, RuleRow, SlotRow, Tables, TypeKind, VariantFieldRow, VariantRow, WriteRow,
};
use crate::property::ValueKind;
use crate::value::Value;

fn number_of(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

/// Add row `id` to `range` when it comes right after it (or starts it). A
/// row that does not leaves the range as it was, so the loader refuses the
/// row as not owned.
fn extend<I: RowId>(range: &mut Rows<I>, id: u32) {
    if range.len == 0 {
        *range = Rows::new(id, 1);
    } else if range.end() == Some(id) {
        range.len = range.len.saturating_add(1);
    }
}

/// What a region's arm shows, as [`Builder::region`] takes it.
#[derive(Clone, Copy)]
pub enum Arm<'a> {
    /// An object of the region's component, on the file's route.
    Object(ObjectId),
    /// On the created route: the object, which the region's component
    /// names, that is the first object of the element made at the arm
    /// ([`Builder::element`]). Its region needs a seat ([`Builder::seat`]).
    Created(ObjectId),
    /// An instance of a component on the file's route, with one fill per
    /// prop of it, in order.
    Component(ComponentId, &'a [ArmFill<'a>]),
    /// An instance of a component on the created route (placed in its
    /// parent), with one fill per prop of it, in order. Its region needs a
    /// seat ([`Builder::seat`]).
    Placed(ComponentId, &'a [ArmFill<'a>]),
}

/// One object of an element, as [`Builder::element`] takes it: the
/// engine's type key, its parent by position among the element's objects
/// before it (none for the first), the plan's object it is when the plan
/// names it, and the properties it is made with.
#[derive(Clone, Copy)]
pub struct MadeObject<'a> {
    pub kind: u16,
    pub parent: Option<u32>,
    pub object: Option<ObjectId>,
    pub constants: &'a [(u16, EngineValue)],
}

/// One engine property a binding whose object is made writes, as
/// [`Builder::bind_made`] takes it: the element, the object's position
/// among its objects, the property's key and its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MadeTarget {
    pub element: ElementId,
    pub position: u32,
    pub property: u16,
    pub kind: ValueKind,
}

/// One parentless engine object of an exit animation definition, as
/// [`Builder::exit_animation`] takes it: its engine type key and constants.
#[derive(Clone, Debug)]
pub struct ExitObject {
    pub kind: u16,
    pub constants: Vec<(u16, EngineValue)>,
}

/// One staged exit animation, packed in element order by [`Builder::finish`].
#[derive(Clone)]
struct StagedExit {
    element: ElementId,
    definition: u32,
    objects: Vec<ExitObject>,
    targets: Vec<ExitTargetRow>,
}

/// One face slot passed to [`Builder::face`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceSlot {
    pub weights: (f64, f64),
    pub italic: bool,
    pub asset: StrId,
}

/// One engine property of a placed child component's root object that a
/// parent binding writes, as [`Builder::bind_site`] takes it: the placed arm,
/// which top-level root element of the shown component, the object's position
/// among that root's objects, the property's key and its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SiteTarget {
    pub arm: ArmId,
    pub root: u32,
    pub position: u32,
    pub property: u16,
    pub kind: ValueKind,
}

/// One parentless engine object of a follow motion's definition, as
/// [`Builder::follow`] takes it.
#[derive(Clone, Copy)]
pub struct MadeFollowPart<'a> {
    pub kind: u16,
    pub constants: &'a [(u16, EngineValue)],
}

/// One parentless engine object of a command-route motion's definition, as
/// [`Builder::motion`] takes it.
#[derive(Clone, Copy)]
pub struct MadeMotionPart<'a> {
    pub kind: u16,
    pub constants: &'a [(u16, EngineValue)],
}


/// When a swipe's control takes no press, as [`Builder::swipe_press`]
/// takes it: never, always, or while the binding of its object under
/// [`DISABLED_KEY`] last wrote true, which `finish` finds among the
/// component's bindings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressDisabled {
    Never,
    Always,
    Bound,
}

/// What an arm gives one prop of the component it instances.
#[derive(Clone, Copy)]
pub enum ArmFill<'a> {
    /// An expression over the region's component's own slots and props,
    /// and in a `for` the item (parameter 0) and its index (parameter 1).
    Value(&'a dyn Fn(&mut Emitter)),
    /// What the region's component does (one of its own actions, or one of
    /// its action props), with one value handed ahead per expression, each
    /// over that component's own slots and props.
    Action(Does, &'a [&'a dyn Fn(&mut Emitter)]),
}

/// Lookup key for shared (non-`Enum`, non-`Shape`) rows in [`Tables::types`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SharedTypeKey {
    Number,
    Boolean,
    Text,
    Duration,
    Moment,
    List(TypeId),
    Optional(TypeId),
    Map { key: TypeId, value: TypeId },
}

impl SharedTypeKey {
    fn of(kind: &TypeKind) -> Option<Self> {
        match *kind {
            TypeKind::Number => Some(Self::Number),
            TypeKind::Boolean => Some(Self::Boolean),
            TypeKind::Text => Some(Self::Text),
            TypeKind::Duration => Some(Self::Duration),
            TypeKind::Moment => Some(Self::Moment),
            TypeKind::List(item) => Some(Self::List(item)),
            TypeKind::Optional(item) => Some(Self::Optional(item)),
            TypeKind::Map { key, value } => Some(Self::Map { key, value }),
            TypeKind::Enum { .. } | TypeKind::Shape { .. } | TypeKind::TaggedEnum { .. } => None,
        }
    }
}

/// Assembles [`Tables`]. A copy goes on from the rows written so far.
#[derive(Clone)]
pub struct Builder {
    t: Tables,
    /// Lookup index beside `t.strings` for O(1) string interning.
    string_index: HashMap<String, StrId>,
    /// Lookup index beside `t.types` for O(1) shared (non-Enum/Shape) type interning.
    type_index: HashMap<SharedTypeKey, TypeId>,
    /// The actions whose home was marked by hand, which `finish` leaves.
    homed: HashSet<ActionId>,
    /// Each component's rows, laid out next to each other by `finish`.
    parts: Vec<Part>,
    /// What each route gives each prop, by route and prop position.
    fills: Vec<(RouteId, u16, Fill)>,
    /// What each row of the router's stack gives each prop.
    stack_fills: Vec<(StackRouteId, u16, Fill)>,
    /// Each route of the router's parameter names and detents, laid out by
    /// `finish`.
    stack_parts: Vec<(Vec<String>, Vec<Detent>)>,
    /// The swipe controls whose `disabled=` is a binding, found by `finish`
    /// once the bindings are laid out.
    bound_presses: Vec<SwipeControlId>,
    /// The router's type and its entries' type, once made.
    router_types: Option<(TypeId, TypeId)>,
    /// The type of a location, once made.
    location_type: Option<TypeId>,
    /// Use-site constants per placed arm, packed into `site_constants` in
    /// arm order by `finish`.
    site_constants: Vec<(ArmId, SiteConstantRow)>,
    /// Exit animations, packed in element order by `finish`.
    exit_animations: Vec<StagedExit>,
}

/// One component's rows as they are added, and its objects' names.
#[derive(Clone, Default)]
struct Part {
    props: Vec<PropRow>,
    slots: Vec<OwnSlotRow>,
    actions: Vec<ComponentActionRow>,
    bindings: Vec<BindingRow>,
    inputs: Vec<InputRow>,
    objects: Vec<String>,
    /// The targets of its bindings whose objects are made, each by the
    /// binding's position among the component's bindings, laid out by
    /// `finish`.
    targets: Vec<(u32, MadeTarget)>,
    /// The use-site targets of its bindings, each by the binding's position
    /// among the component's bindings, laid out by `finish`.
    site_targets: Vec<(u32, SiteTarget)>,
    /// Shared-element declarations of this component, with optional local
    /// binding index resolved to global `BindingId` during `finish`.
    shared_elements: Vec<(Option<u32>, crate::scene::SharedElementRow)>,
    /// Action props made by [`Builder::handler`], each filled by every route
    /// of the component with the root action it named.
    filled: Vec<(u16, ActionId)>,
}

/// The names the builder gave each component's objects, for a test to find
/// an object by name. The scene pool, which would hold them, is not in this
/// crate.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SceneNames {
    names: Vec<(ComponentId, ObjectId, String)>,
}

impl SceneNames {
    /// The object of `component` named `name`, the first if more share it.
    pub fn object(&self, component: ComponentId, name: &str) -> Option<ObjectId> {
        self.names.iter().find(|(c, _, n)| *c == component && n == name).map(|(_, o, _)| *o)
    }

    /// The name of an object of `component`.
    pub fn name(&self, component: ComponentId, object: ObjectId) -> Option<&str> {
        self.names.iter().find(|(c, o, _)| *c == component && *o == object).map(|(_, _, n)| n.as_str())
    }

    /// Every named object of `component`, as `(ObjectId, name)` pairs.
    pub fn of_component(&self, component: ComponentId) -> impl Iterator<Item = (ObjectId, &str)> {
        self.names.iter().filter(move |(c, _, _)| *c == component).map(|(_, o, n)| (*o, n.as_str()))
    }

    /// All `(ComponentId, ObjectId, name)` entries in insertion order.
    pub fn entries(&self) -> &[(ComponentId, ObjectId, String)] {
        &self.names
    }

    /// Constructs [`SceneNames`] from raw `(ComponentId, ObjectId, name)` entries.
    pub fn from_entries(names: Vec<(ComponentId, ObjectId, String)>) -> Self {
        Self { names }
    }
}

impl Builder {
    /// A plan for this app and Experience at this published version, needing
    /// the current machine level and no features.
    pub fn new(app: &str, experience: &str, version: u32) -> Builder {
        let mut builder = Builder {
            t: Tables {
                header: Header {
                    level: MACHINE_LEVEL,
                    app: StrId(0),
                    experience: StrId(0),
                    version,
                    needs_server: false,
                    kind: PlanKind::Experience,
                },
                types: Vec::new(),
                fields: Vec::new(),
                rules: Vec::new(),
                enum_values: Vec::new(),
                word_order: Vec::new(),
                variants: Vec::new(),
                variant_fields: Vec::new(),
                variant_order: Vec::new(),
                features: Vec::new(),
                slots: Vec::new(),
                derives: Vec::new(),
                actions: Vec::new(),
                writes: Vec::new(),
                components: Vec::new(),
                props: Vec::new(),
                component_slots: Vec::new(),
                component_actions: Vec::new(),
                bindings: Vec::new(),
                regions: Vec::new(),
                arms: Vec::new(),
                object_arms: Vec::new(),
                elements: Vec::new(),
                element_objects: Vec::new(),
                constants: Vec::new(),
                binding_targets: Vec::new(),
                site_constants: Vec::new(),
                site_targets: Vec::new(),
                exit_animations: Vec::new(),
                exit_objects: Vec::new(),
                exit_constants: Vec::new(),
                exit_targets: Vec::new(),
                faces: Vec::new(),
                face_slots: Vec::new(),
                follows: Vec::new(),
                follow_parts: Vec::new(),
                follow_constants: Vec::new(),
                follow_targets: Vec::new(),
                motions: Vec::new(),
                motion_parts: Vec::new(),
                motion_constants: Vec::new(),
                motion_targets: Vec::new(),
                motion_inputs: Vec::new(),
                motion_triggers: Vec::new(),
                arm_props: Vec::new(),
                handed: Vec::new(),
                inputs: Vec::new(),
                engine_events: Vec::new(),
                event_arguments: Vec::new(),
                routes: Vec::new(),
                route_props: Vec::new(),
                router: None,
                stack_routes: Vec::new(),
                path_params: Vec::new(),
                detents: Vec::new(),
                stack_props: Vec::new(),
                swipe_controls: Vec::new(),
                swipe_sides: Vec::new(),
                islands: Vec::new(),
                anchors: Vec::new(),
                overlays: Vec::new(),
                handlers: Vec::new(),
                arguments: Vec::new(),
                entries: Vec::new(),
                exits: Vec::new(),
                entry_wait_reads: Vec::new(),
                goal: None,
                externs: Vec::new(),
                mutations: Vec::new(),
                refreshes: Vec::new(),
                reads: Vec::new(),
                prepared: Vec::new(),
                resources: Vec::new(),
                facts: Vec::new(),
                tasks: Vec::new(),
                hearings: Vec::new(),
                assets: Vec::new(),
                transitions: Vec::new(),
                shared_elements: Vec::new(),
                strings: Vec::new(),
                code: Vec::new(),
                data: Vec::new(),
            },
            string_index: HashMap::new(),
            type_index: HashMap::new(),
            homed: HashSet::new(),
            parts: Vec::new(),
            fills: Vec::new(),
            stack_fills: Vec::new(),
            stack_parts: Vec::new(),
            bound_presses: Vec::new(),
            router_types: None,
            location_type: None,
            site_constants: Vec::new(),
            exit_animations: Vec::new(),
        };
        builder.t.header.app = builder.string(app);
        builder.t.header.experience = builder.string(experience);
        builder
    }

    /// The machine level the plan says it needs.
    pub fn level(&mut self, level: u32) -> &mut Builder {
        self.t.header.level = level;
        self
    }

    /// Whether the program ever needs the server, as the compiler would
    /// work it out. Taken as given.
    pub fn needs_server(&mut self, needs: bool) -> &mut Builder {
        self.t.header.needs_server = needs;
        self
    }

    /// Make this a server program: what the steps beneath `send server`
    /// lines compile to. Its entries are added with [`Builder::answering`].
    pub fn server_program(&mut self) -> &mut Builder {
        self.t.header.kind = PlanKind::Server;
        self
    }

    /// Whether this builder is writing an Experience plan or a server program.
    pub fn kind(&self) -> PlanKind {
        self.t.header.kind
    }

    pub fn feature(&mut self, name: &str) -> FeatureId {
        let name = self.string(name);
        self.t.features.push(FeatureRow { name });
        FeatureId(number_of(self.t.features.len().saturating_sub(1)))
    }

    /// The string's entry in the pool, added once.
    pub fn string(&mut self, s: &str) -> StrId {
        if let Some(&id) = self.string_index.get(s) {
            return id;
        }
        let id = StrId(number_of(self.t.strings.len()));
        let owned = s.to_owned();
        self.t.strings.push(owned.clone());
        self.string_index.insert(owned, id);
        id
    }

    /// A constant in the data pool.
    pub fn constant(&mut self, value: Value) -> DataId {
        self.t.data.push(value);
        DataId(number_of(self.t.data.len().saturating_sub(1)))
    }

    /// A type row. A kind with no rows of its own is added once.
    pub fn ty(&mut self, kind: TypeKind) -> TypeId {
        if let Some(key) = SharedTypeKey::of(&kind) {
            if let Some(&id) = self.type_index.get(&key) {
                return id;
            }
            let id = TypeId(number_of(self.t.types.len()));
            self.t.types.push(kind);
            self.type_index.insert(key, id);
            return id;
        }
        self.t.types.push(kind);
        TypeId(number_of(self.t.types.len().saturating_sub(1)))
    }

    pub fn number(&mut self) -> TypeId {
        self.ty(TypeKind::Number)
    }

    pub fn boolean(&mut self) -> TypeId {
        self.ty(TypeKind::Boolean)
    }

    pub fn text(&mut self) -> TypeId {
        self.ty(TypeKind::Text)
    }

    pub fn duration(&mut self) -> TypeId {
        self.ty(TypeKind::Duration)
    }

    pub fn moment(&mut self) -> TypeId {
        self.ty(TypeKind::Moment)
    }

    pub fn list(&mut self, item: TypeId) -> TypeId {
        self.ty(TypeKind::List(item))
    }

    pub fn optional(&mut self, item: TypeId) -> TypeId {
        self.ty(TypeKind::Optional(item))
    }

    /// An enum with these values, in order.
    pub fn enumeration(&mut self, names: &[&str]) -> TypeId {
        let id = TypeId(number_of(self.t.types.len()));
        let start = number_of(self.t.enum_values.len());
        for name in names {
            let name = self.string(name);
            self.t.enum_values.push(EnumValueRow { of: id, name });
        }
        let values: Rows<EnumValueId> = Rows::new(start, number_of(names.len()));
        self.t.types.push(TypeKind::Enum { values });
        id
    }

    /// A shape with these fields, in order.
    pub fn shape(&mut self, fields: &[(&str, TypeId)]) -> TypeId {
        self.shape_labelled(None, &fields.iter().map(|(name, ty)| (*name, *ty, None)).collect::<Vec<_>>())
    }

    /// A nominal tagged enum with these variants and their payload fields, in order.
    pub fn tagged_enum(&mut self, variants: &[(&str, &[(&str, TypeId)])]) -> TypeId {
        let id = TypeId(number_of(self.t.types.len()));
        let start = number_of(self.t.variants.len());
        for (variant_name, payload_fields) in variants {
            let variant_id = VariantId(number_of(self.t.variants.len()));
            let name = self.string(variant_name);
            let fields_start = number_of(self.t.variant_fields.len());
            for (field_name, field_ty) in *payload_fields {
                let field_name = self.string(field_name);
                self.t.variant_fields.push(VariantFieldRow {
                    variant: variant_id,
                    name: field_name,
                    ty: *field_ty,
                });
            }
            let fields: Rows<VariantFieldId> = Rows::new(fields_start, number_of(payload_fields.len()));
            self.t.variants.push(VariantRow {
                enum_ty: id,
                name,
                fields,
            });
        }
        let variants: Rows<VariantId> = Rows::new(start, number_of(variants.len()));
        self.t.types.push(TypeKind::TaggedEnum { variants });
        id
    }

    /// A shape with an optional human-readable label and fields with optional
    /// human-readable labels, in order (UNIV-7310).
    pub fn shape_labelled(&mut self, label: Option<&str>, fields: &[(&str, TypeId, Option<&str>)]) -> TypeId {
        let id = TypeId(number_of(self.t.types.len()));
        let start = number_of(self.t.fields.len());
        let label = label.map(|text| self.string(text));
        for (name, ty, field_label) in fields {
            let name = self.string(name);
            let field_label = field_label.map(|text| self.string(text));
            self.t.fields.push(FieldRow {
                shape: id,
                name,
                ty: *ty,
                label: field_label,
            });
        }
        let fields: Rows<FieldId> = Rows::new(start, number_of(fields.len()));
        self.t.types.push(TypeKind::Shape { fields, label });
        id
    }

    /// The field of `shape` named `name`, by its row of `fields`. With no
    /// such field it is the row past the last, which the loader refuses
    /// wherever it is named.
    pub fn field_of(&self, shape: TypeId, name: &str) -> FieldId {
        let found = self
            .t
            .fields
            .iter()
            .position(|field| field.shape == shape && self.t.string(field.name) == Some(name));
        FieldId(number_of(found.unwrap_or(self.t.fields.len())))
    }

    /// A rule on the field of `shape` named `name` ([`Builder::field_of`]).
    pub fn rule(&mut self, shape: TypeId, name: &str, kind: RuleKind) -> &mut Builder {
        let field = self.field_of(shape, name);
        self.t.rules.push(RuleRow { field, kind });
        self
    }

    /// A root slot in the record, its starting value given by an expression.
    pub fn slot(&mut self, name: &str, ty: TypeId, start: impl FnOnce(&mut Emitter)) -> SlotId {
        let name = self.string(name);
        let start = self.body(|e| {
            start(e);
            e.ret();
        });
        self.t.slots.push(SlotRow {
            name,
            ty,
            start,
            in_record: true,
            saved: false,
            persist: false,
        });
        SlotId(number_of(self.t.slots.len().saturating_sub(1)))
    }

    /// The slot is saved to the server as the person goes.
    pub fn slot_saved(&mut self, slot: SlotId) -> &mut Builder {
        if let Some(row) = self.t.slots.get_mut(slot.index()) {
            row.saved = true;
        }
        self
    }

    /// The author marked the slot `persist`. It marks only that: the slot
    /// is saved too ([`Builder::slot_saved`]), and the loader refuses one
    /// marked `persist` that is not saved.
    pub fn slot_persist(&mut self, slot: SlotId) -> &mut Builder {
        if let Some(row) = self.t.slots.get_mut(slot.index()) {
            row.persist = true;
        }
        self
    }
}

/// Marks saved, in finished tables, each slot that a condition reads: a
/// task's `when`, its key, its waiting condition, the moment of an
/// `after(next ...)`, and an `exit when`, read directly, through a derive,
/// or through a read whose status or value it reads (what that read's
/// arguments and `when` read, [`slots_read`]). The server judges each
/// of them after an ending, and an ending carries only saved state. The
/// author writes no word for it. A slot outside the record is not marked,
/// and neither is the router's, which the loader refuses saved. Marking
/// twice changes nothing.
///
/// What a task's action reads is not marked: that is the author's
/// `persist`, which the compiler holds such an action to
/// (`persist.missing`). Entries and goals read no state.
pub fn save_what_conditions_read(t: &mut Tables) {
    // The bodies whose reads are saved. A later rule that also saves what
    // a task's action reads adds that body here, and nowhere else.
    let mut bodies = Vec::new();
    for task in &t.tasks {
        bodies.push(task.when);
        bodies.extend(task.key);
        bodies.extend(task.waits);
        if let Schedule::AfterMoment(moment) = task.schedule {
            bodies.push(moment);
        }
    }
    bodies.extend(t.exits.iter().map(|exit| exit.condition));
    let read = slots_read(t, &bodies);
    let router = t.router.map(|router| router.slot.index());
    for (index, (row, read)) in t.slots.iter_mut().zip(read).enumerate() {
        if read && row.in_record && router != Some(index) {
            row.saved = true;
        }
    }
}

/// Which slots `bodies` read, one mark for each row of `slots`: each slot a
/// body reads, each slot a derive it reads reads, and each slot a read it
/// reads reads, closed over any chain of derives and reads. How long a
/// derive has been true (`since`) reads that derive. A read's status
/// (`pending`, `failed`, `current`, its failure) and its value read the
/// read, and a read reads what its arguments and its `when` read: its
/// status is worked out from them, so a slot they read decides it. Each
/// derive and read is looked at once. A body or row out of range reads
/// nothing.
pub fn slots_read(t: &Tables, bodies: &[Code]) -> Vec<bool> {
    let mut slots = vec![false; t.slots.len()];
    let mut derives = vec![false; t.derives.len()];
    let mut reads = vec![false; t.reads.len()];
    let mut todo: Vec<Code> = bodies.to_vec();
    while let Some(code) = todo.pop() {
        for instr in t.body(code).unwrap_or(&[]) {
            match instr {
                Instr::Slot(slot) => {
                    if let Some(mark) = slots.get_mut(slot.index()) {
                        *mark = true;
                    }
                }
                Instr::Derive(derive) | Instr::SinceFact(FactRef::Derive(derive)) => {
                    if let (Some(mark), Some(row)) = (derives.get_mut(derive.index()), t.derives.get(derive.index()))
                        && !*mark
                    {
                        *mark = true;
                        todo.push(row.body);
                    }
                }
                Instr::ReadValue(read)
                | Instr::ReadPending(read)
                | Instr::ReadFailed(read)
                | Instr::ReadCurrent(read)
                | Instr::ReadFailure { read, .. } => {
                    if let (Some(mark), Some(row)) = (reads.get_mut(read.index()), t.reads.get(read.index()))
                        && !*mark
                    {
                        *mark = true;
                        todo.push(row.arguments);
                        todo.extend(row.when);
                    }
                }
                _ => {}
            }
        }
    }
    slots
}

impl Builder {
    /// A derive, its value given by an expression.
    pub fn derive(&mut self, name: &str, ty: TypeId, body: impl FnOnce(&mut Emitter)) -> DeriveId {
        self.derive_row(name, ty, false, body)
    }

    /// A boolean derive marked as a fact: the record keeps the moment it
    /// last became true, which `since` reads.
    pub fn derive_fact(&mut self, name: &str, body: impl FnOnce(&mut Emitter)) -> DeriveId {
        let ty = self.boolean();
        self.derive_row(name, ty, true, body)
    }

    fn derive_row(&mut self, name: &str, ty: TypeId, fact: bool, body: impl FnOnce(&mut Emitter)) -> DeriveId {
        let name = self.string(name);
        let body = self.body(|e| {
            body(e);
            e.ret();
        });
        self.t.derives.push(DeriveRow { name, ty, body, fact });
        DeriveId(number_of(self.t.derives.len().saturating_sub(1)))
    }

    /// A resource of type `ty`, coming from `from`.
    pub fn resource(&mut self, name: &str, ty: TypeId, from: Place, host_sets: bool) -> ResourceId {
        let name = self.string(name);
        self.t.resources.push(ResourceRow {
            name,
            ty,
            from,
            host_sets,
            holder: false,
        });
        ResourceId(number_of(self.t.resources.len().saturating_sub(1)))
    }

    /// Marks a resource holder-owned: each holder of a record keeps its own
    /// of it, taken whole when the record changes hands.
    pub fn resource_holder(&mut self, resource: ResourceId) -> &mut Builder {
        if let Some(row) = self.t.resources.get_mut(resource.index()) {
            row.holder = true;
        }
        self
    }

    /// A fact the host hands in, of type `ty`, starting at `start`.
    pub fn fact(&mut self, name: &str, ty: TypeId, start: Value) -> FactId {
        let name = self.string(name);
        let start = self.constant(start);
        self.t.facts.push(FactRow { name, ty, start, holder: false, call: None });
        FactId(number_of(self.t.facts.len().saturating_sub(1)))
    }

    /// Says what call a fact answers: `function`, declared in the file at
    /// `library`, whose parameters are `params` in order, given `arguments`
    /// by position (`none` for an optional the call leaves out).
    pub fn fact_call(&mut self, fact: FactId, library: &str, function: &str, params: &[(&str, TypeId)], arguments: &[Value]) -> &mut Builder {
        let library = self.string(library);
        let function = self.string(function);
        let params = self.shape(params);
        let start = number_of(self.t.data.len());
        self.t.data.extend_from_slice(arguments);
        let arguments: Rows<DataId> = Rows::new(start, number_of(arguments.len()));
        if let Some(row) = self.t.facts.get_mut(fact.index()) {
            row.call = Some(FactCall { library, function, params, arguments });
        }
        self
    }

    /// Marks a fact holder-owned: each holder of a record keeps its own of
    /// it, taken whole when the record changes hands.
    pub fn fact_holder(&mut self, fact: FactId) -> &mut Builder {
        if let Some(row) = self.t.facts.get_mut(fact.index()) {
            row.holder = true;
        }
        self
    }

    /// A task: armed while `when` holds, running `action` when `schedule`
    /// says.
    pub fn task(
        &mut self,
        name: &str,
        when: impl FnOnce(&mut Emitter),
        schedule: TaskSchedule<'_>,
        action: ActionId,
    ) -> TaskId {
        let name = self.string(name);
        let when = self.body(|e| {
            when(e);
            e.ret();
        });
        let schedule = match schedule {
            TaskSchedule::After(ms) => Schedule::After(ms),
            TaskSchedule::AfterMoment(write) => Schedule::AfterMoment(self.body(|e| {
                write(e);
                e.ret();
            })),
            TaskSchedule::Every(ms) => Schedule::Every(ms),
            TaskSchedule::Change => Schedule::Change,
        };
        self.t.tasks.push(TaskRow {
            name,
            when,
            key: None,
            schedule,
            action,
            phone: false,
            starts: None,
            waits: None,
            within: None,
            else_: None,
        });
        TaskId(number_of(self.t.tasks.len().saturating_sub(1)))
    }

    /// A task's key: a body giving a string, number, boolean or enum value.
    pub fn task_key(&mut self, task: TaskId, key: impl FnOnce(&mut Emitter)) -> &mut Builder {
        let code = self.body(|e| {
            key(e);
            e.ret();
        });
        if let Some(row) = self.t.tasks.get_mut(task.index()) {
            row.key = Some(code);
        }
        self
    }

    /// A task marked her phone's: its `when` or key reads what only the
    /// person's phone knows.
    pub fn task_phone(&mut self, task: TaskId) -> &mut Builder {
        if let Some(row) = self.t.tasks.get_mut(task.index()) {
            row.phone = true;
        }
        self
    }

    /// A task that can start a record through `entry`, an `on rest` entry:
    /// its side's shared row, or its own.
    pub fn task_starts(&mut self, task: TaskId, entry: EntryId) -> &mut Builder {
        if let Some(row) = self.t.tasks.get_mut(task.index()) {
            row.starts = Some(entry);
        }
        self
    }

    /// A task's waiting condition: a boolean body, which the compiler
    /// writes reading no fact outside `since`. A
    /// task has none until this is called, as a standing task has none.
    pub fn task_waits(&mut self, task: TaskId, waits: impl FnOnce(&mut Emitter)) -> &mut Builder {
        let code = self.body(|e| {
            waits(e);
            e.ret();
        });
        if let Some(row) = self.t.tasks.get_mut(task.index()) {
            row.waits = Some(code);
        }
        self
    }

    /// The owed delivery window (`within <dur>`) for a timed task whose action
    /// needs a client.
    pub fn task_within(&mut self, task: TaskId, ms: i64) -> &mut Builder {
        if let Some(row) = self.t.tasks.get_mut(task.index()) {
            row.within = Some(ms);
        }
        self
    }

    /// The fallback action (`else <action>`) run when a timed task's `within`
    /// deadline expires while away.
    pub fn task_else(&mut self, task: TaskId, action: ActionId) -> &mut Builder {
        if let Some(row) = self.t.tasks.get_mut(task.index()) {
            row.else_ = Some(action);
        }
        self
    }

    /// An action with these parameters, declared writes (in any order; they
    /// are listed in slot order) and statements. Its body ends by returning
    /// `none`. Its home is `client` when the body presents or calls a `runs
    /// client` extern declared before it, as the compiler would mark it, and
    /// `either` otherwise; [`Builder::home`] changes it.
    pub fn action(
        &mut self,
        name: &str,
        params: &[(&str, TypeId)],
        writes: &[SlotId],
        body: impl FnOnce(&mut Emitter),
    ) -> ActionId {
        let id = ActionId(number_of(self.t.actions.len()));
        let name = self.string(name);
        let params = self.shape(params);
        let start = number_of(self.t.writes.len());
        // The format lists an action's writes in slot order.
        let mut sorted = writes.to_vec();
        sorted.sort();
        for slot in sorted {
            self.t.writes.push(WriteRow { action: id, slot });
        }
        let writes: Rows<WriteId> = Rows::new(start, number_of(writes.len()));
        let body = self.body(|e| {
            body(e);
            e.none();
            e.ret();
        });
        let needs_client = self.t.body(body).unwrap_or(&[]).iter().any(|instr| match instr {
            Instr::Go { .. } | Instr::Haptic { .. } => true,
            Instr::Router(op) => op.grows(),
            Instr::Send(ext) | Instr::SendInto { ext, .. } => {
                self.t.externs.get(ext.index()).is_some_and(|x| x.place == Place::Client)
            }
            _ => false,
        });
        self.t.actions.push(ActionRow {
            name,
            params,
            writes,
            body,
            home: if needs_client { Home::Client } else { Home::Either },
        });
        id
    }

    /// Mark an action's home.
    pub fn home(&mut self, action: ActionId, home: Home) -> &mut Builder {
        if let Some(row) = self.t.actions.get_mut(action.index()) {
            row.home = home;
            self.homed.insert(action);
        }
        self
    }

    /// A component, with one object, its root, named `root`. Its rows are
    /// laid out by `finish`.
    pub fn component(&mut self, name: &str) -> ComponentId {
        let name = self.string(name);
        self.t.components.push(ComponentRow {
            name,
            props: Rows::empty(),
            slots: Rows::empty(),
            actions: Rows::empty(),
            bindings: Rows::empty(),
            regions: Rows::empty(),
            inputs: Rows::empty(),
            engine_events: Rows::empty(),
            objects: 1,
            root: ObjectId(0),
            canvas: 0,
            system_bars: crate::flow::ComponentSystemBars::default(),
        });
        self.parts.push(Part {
            objects: vec!["root".to_owned()],
            ..Part::default()
        });
        ComponentId(number_of(self.t.components.len().saturating_sub(1)))
    }

    /// The color a host clears a surface presenting `component` to.
    pub fn canvas(&mut self, component: ComponentId, argb: u32) -> &mut Builder {
        if let Some(row) = self.t.components.get_mut(component.index()) {
            row.canvas = argb;
        }
        self
    }

    /// System bar appearance metadata for `component`'s root element.
    pub fn system_bars(&mut self, component: ComponentId, bars: crate::flow::ComponentSystemBars) -> &mut Builder {
        if let Some(row) = self.t.components.get_mut(component.index()) {
            row.system_bars = bars;
        }
        self
    }

    fn part(&mut self, component: ComponentId) -> Option<&mut Part> {
        self.parts.get_mut(component.index())
    }

    /// Another object of a component's scene, named for tests.
    pub fn object(&mut self, component: ComponentId, name: &str) -> ObjectId {
        let Some(part) = self.part(component) else {
            return ObjectId(u32::MAX);
        };
        part.objects.push(name.to_owned());
        ObjectId(number_of(part.objects.len().saturating_sub(1)))
    }

    /// The names given to every component's objects so far.
    pub fn scene_names(&self) -> SceneNames {
        let mut names = Vec::new();
        for (c, part) in self.parts.iter().enumerate() {
            for (o, name) in part.objects.iter().enumerate() {
                names.push((ComponentId(number_of(c)), ObjectId(number_of(o)), name.clone()));
            }
        }
        SceneNames { names }
    }

    fn prop(&mut self, component: ComponentId, name: &str, ty: PropType) -> u16 {
        let name = self.string(name);
        let Some(part) = self.part(component) else {
            return u16::MAX;
        };
        part.props.push(PropRow { component, name, ty });
        u16::try_from(part.props.len().saturating_sub(1)).unwrap_or(u16::MAX)
    }

    /// A value prop of a component, by its position among its props.
    pub fn value_prop(&mut self, component: ComponentId, name: &str, ty: TypeId) -> u16 {
        self.prop(component, name, PropType::Value(ty))
    }

    /// An action prop of a component taking these arguments.
    pub fn action_prop(&mut self, component: ComponentId, name: &str, params: &[(&str, TypeId)]) -> u16 {
        let shape = self.shape(params);
        self.prop(component, name, PropType::Action(shape))
    }

    /// One of a component's own slots, its starting value an expression over
    /// its props; by its position among its slots.
    pub fn own_slot(&mut self, component: ComponentId, name: &str, ty: TypeId, start: impl FnOnce(&mut Emitter)) -> u16 {
        let name = self.string(name);
        let start = self.body(|e| {
            start(e);
            e.ret();
        });
        let Some(part) = self.part(component) else {
            return u16::MAX;
        };
        part.slots.push(OwnSlotRow { component, name, ty, start });
        u16::try_from(part.slots.len().saturating_sub(1)).unwrap_or(u16::MAX)
    }

    /// One of a component's own actions, with these parameters and
    /// statements; by its position among its actions. Its body ends by
    /// returning `none`.
    pub fn component_action(
        &mut self,
        component: ComponentId,
        name: &str,
        params: &[(&str, TypeId)],
        body: impl FnOnce(&mut Emitter),
    ) -> u16 {
        let name = self.string(name);
        let params = self.shape(params);
        let body = self.body(|e| {
            body(e);
            e.none();
            e.ret();
        });
        let Some(part) = self.part(component) else {
            return u16::MAX;
        };
        part.actions.push(ComponentActionRow { component, name, params, body });
        u16::try_from(part.actions.len().saturating_sub(1)).unwrap_or(u16::MAX)
    }

    fn binding(&mut self, component: ComponentId, object: ObjectId, key: &str, when: When, value: impl FnOnce(&mut Emitter)) {
        let key = self.string(key);
        let value = self.body(|e| {
            value(e);
            e.ret();
        });
        if let Some(part) = self.part(component) {
            part.bindings.push(BindingRow {
                component,
                object,
                key,
                value,
                when,
            });
        }
    }

    /// A property of an object set from an expression over the component's
    /// own slots and props, written by the machine when its inputs change.
    pub fn bind(&mut self, component: ComponentId, object: ObjectId, key: &str, value: impl FnOnce(&mut Emitter)) {
        self.binding(component, object, key, When::Changes, value);
    }

    /// A binding the Drawing host works out every frame.
    pub fn bind_every_frame(&mut self, component: ComponentId, object: ObjectId, key: &str, value: impl FnOnce(&mut Emitter)) {
        self.binding(component, object, key, When::EveryFrame, value);
    }

    /// A region of `component` controlling `object`: an `if`, its hidden
    /// form or a `match` with these arms, its subject an expression over the
    /// component's own slots and props. Its reset is the one its kind
    /// takes. A component's regions are rows next to each other, so they are
    /// added one component at a time.
    pub fn region(
        &mut self,
        component: ComponentId,
        kind: RegionKind,
        object: ObjectId,
        subject: impl FnOnce(&mut Emitter),
        arms: &[Arm],
    ) -> RegionId {
        let subject = self.body(|e| {
            subject(e);
            e.ret();
        });
        self.add_region(component, kind, object, Some(subject), None, None, arms)
    }

    /// A use in `component`'s view, shown in `object`: one instance of the
    /// arm's component for as long as `component`'s instance lives.
    pub fn use_of(&mut self, component: ComponentId, object: ObjectId, arm: Arm) -> RegionId {
        self.add_region(component, RegionKind::Use, object, None, None, None, core::slice::from_ref(&arm))
    }

    /// A `children` slot placement in `component`'s view, seated in `object`
    /// at `seat`: renders the enclosing use site's passed `SlotFill` directly
    /// under `object`.
    pub fn children(&mut self, component: ComponentId, object: ObjectId, seat: Seat) -> RegionId {
        let id = self.add_region(component, RegionKind::Children, object, None, None, None, &[]);
        self.seat(id, seat);
        id
    }

    /// A conditional `children` slot placement (`if cond { children }`), seated
    /// in `object` at `seat`: renders the enclosing use site's `SlotFill`
    /// while `condition` evaluates to true.
    pub fn children_when(
        &mut self,
        component: ComponentId,
        object: ObjectId,
        seat: Seat,
        condition: impl FnOnce(&mut Emitter),
    ) -> RegionId {
        let subject = self.body(|e| {
            condition(e);
            e.ret();
        });
        let id = self.add_region(component, RegionKind::Children, object, Some(subject), None, None, &[]);
        self.seat(id, seat);
        id
    }

    /// Attach a passed `SlotFill` component and its prop fills (evaluated in
    /// the caller's scope) to component-showing arm `arm`.
    pub fn arm_slot(&mut self, arm: ArmId, component: ComponentId, fills: &[ArmFill]) {
        let start = number_of(self.t.arm_props.len());
        let mut made = Vec::with_capacity(fills.len());
        for (offset, fill) in fills.iter().enumerate() {
            made.push(match fill {
                ArmFill::Value(value) => ArmPropFill::Value(self.body(|e| {
                    value(e);
                    e.ret();
                })),
                ArmFill::Action(does, values) => {
                    let row = ArmPropId(start.saturating_add(number_of(offset)));
                    let first = number_of(self.t.handed.len());
                    for value in values.iter() {
                        let body = self.body(|e| {
                            value(e);
                            e.ret();
                        });
                        self.t.handed.push(HandedRow { fill: row, body });
                    }
                    ArmPropFill::Action {
                        does: *does,
                        values: Rows::<HandedId>::new(first, number_of(values.len())),
                    }
                }
            });
        }
        self.t.arm_props.extend(made.iter().map(|fill| ArmPropRow { arm, fill: *fill }));
        let props = Rows::<ArmPropId>::new(start, number_of(made.len()));
        if let Some(row) = self.t.arms.get_mut(arm.index()) {
            row.slot = Some(SlotFill { component, props });
        }
    }

    /// A `for` of `component` mounting rows in `object`: its subject a list
    /// of `item` over the component's own slots and props, its key an
    /// expression over one item (parameter 0), and one row of `component`
    /// per item.
    pub fn for_each(
        &mut self,
        component: ComponentId,
        object: ObjectId,
        item: TypeId,
        list: impl FnOnce(&mut Emitter),
        key: impl FnOnce(&mut Emitter),
        row: Arm,
    ) -> RegionId {
        let key = self.body(|e| {
            key(e);
            e.ret();
        });
        let list = self.body(|e| {
            list(e);
            e.ret();
        });
        self.add_region(component, RegionKind::For, object, Some(list), Some(key), Some(item), core::slice::from_ref(&row))
    }

    #[allow(clippy::too_many_arguments)]
    fn add_region(
        &mut self,
        component: ComponentId,
        kind: RegionKind,
        object: ObjectId,
        subject: Option<Code>,
        key: Option<Code>,
        item: Option<TypeId>,
        arms: &[Arm],
    ) -> RegionId {
        let id = RegionId(number_of(self.t.regions.len()));
        let mut shows = Vec::with_capacity(arms.len());
        for arm in arms {
            shows.push(match arm {
                Arm::Object(object) => (ArmRoute::File, Shows::Object(*object)),
                Arm::Created(object) => (ArmRoute::Created, Shows::Object(*object)),
                Arm::Component(child, fills) | Arm::Placed(child, fills) => {
                    let route = if matches!(arm, Arm::Placed(..)) { ArmRoute::Created } else { ArmRoute::File };
                    let start = number_of(self.t.arm_props.len());
                    let mut made = Vec::with_capacity(fills.len());
                    for (offset, fill) in fills.iter().enumerate() {
                        made.push(match fill {
                            ArmFill::Value(value) => ArmPropFill::Value(self.body(|e| {
                                value(e);
                                e.ret();
                            })),
                            ArmFill::Action(does, values) => {
                                let row = ArmPropId(start.saturating_add(number_of(offset)));
                                let first = number_of(self.t.handed.len());
                                for value in values.iter() {
                                    let body = self.body(|e| {
                                        value(e);
                                        e.ret();
                                    });
                                    self.t.handed.push(HandedRow { fill: row, body });
                                }
                                ArmPropFill::Action {
                                    does: *does,
                                    values: Rows::<HandedId>::new(first, number_of(values.len())),
                                }
                            }
                        });
                    }
                    let arm = ArmId(number_of(self.t.arms.len().saturating_add(shows.len())));
                    self.t.arm_props.extend(made.iter().map(|fill| ArmPropRow { arm, fill: *fill }));
                    (
                        route,
                        Shows::Component {
                            component: *child,
                            props: Rows::<ArmPropId>::new(start, number_of(made.len())),
                        },
                    )
                }
            });
        }
        let start = number_of(self.t.arms.len());
        self.t.arms.extend(shows.iter().map(|(route, shows)| ArmRow {
            region: id,
            route: *route,
            shows: *shows,
            site: Rows::empty(),
            slot: None,
        }));
        // An object an arm on the file's route shows sits beneath that arm;
        // the element made at a created arm says so of its objects.
        if matches!(kind, RegionKind::If | RegionKind::Hidden | RegionKind::Match) {
            for (offset, shows) in shows.iter().enumerate() {
                if let (ArmRoute::File, Shows::Object(object)) = shows {
                    let arm = ArmId(start.saturating_add(number_of(offset)));
                    self.t.object_arms.push(ObjectArmRow { component, object: *object, arm });
                }
            }
        }
        self.t.regions.push(RegionRow {
            component,
            kind,
            subject,
            key,
            item,
            object,
            reset: kind.resets(),
            arms: Rows::<ArmId>::new(start, number_of(shows.len())),
            seat: None,
        });
        if let Some(row) = self.t.components.get_mut(component.index()) {
            extend(&mut row.regions, id.0);
        }
        id
    }

    /// An element of created content in `component`, made at `at`, with
    /// these objects in tree order. A component's elements are rows next to
    /// each other in view order, so they are added one component at a time.
    pub fn element(&mut self, component: ComponentId, at: ElementAt, objects: &[MadeObject]) -> ElementId {
        let id = ElementId(number_of(self.t.elements.len()));
        let first = number_of(self.t.element_objects.len());
        for made in objects {
            let start = number_of(self.t.constants.len());
            self.t.constants.extend(made.constants.iter().map(|(property, value)| ConstantRow {
                property: *property,
                value: value.clone(),
            }));
            self.t.element_objects.push(ElementObjectRow {
                kind: made.kind,
                parent: made.parent,
                constants: Rows::new(start, number_of(made.constants.len())),
                object: made.object,
            });
        }
        self.t.elements.push(ElementRow {
            component,
            at,
            objects: Rows::new(first, number_of(objects.len())),
        });
        id
    }

    /// One command-route follow motion in `component`. Rows must be added in
    /// ascending order of `component`.
    pub fn follow(
        &mut self,
        component: ComponentId,
        arm: Option<ArmId>,
        parts: &[MadeFollowPart<'_>],
        animation: u32,
        targets: &[FollowRef],
        source: FollowRef,
    ) -> FollowId {
        let id = FollowId(number_of(self.t.follows.len()));
        let first_part = number_of(self.t.follow_parts.len());
        for part in parts {
            let start = number_of(self.t.follow_constants.len());
            self.t.follow_constants.extend(part.constants.iter().map(|(property, value)| ConstantRow {
                property: *property,
                value: value.clone(),
            }));
            self.t.follow_parts.push(FollowPartRow {
                kind: part.kind,
                constants: Rows::new(start, number_of(part.constants.len())),
            });
        }
        let first_target = number_of(self.t.follow_targets.len());
        self.t.follow_targets.extend(targets.iter().copied().map(|target| FollowTargetRow { target }));
        self.t.follows.push(FollowRow {
            component,
            arm,
            parts: Rows::new(first_part, number_of(parts.len())),
            animation,
            targets: Rows::new(first_target, number_of(targets.len())),
            source,
        });
        id
    }

    /// One command-route time-based animation or animator in `component`.
    /// Rows must be added in ascending order of `component`. Each `(name, part)`
    /// in `inputs` names an input previously added to `component` via
    /// [`Builder::input`]; its `InputId` is finalized when `finish` lays out
    /// component inputs.
    #[allow(clippy::too_many_arguments)]
    pub fn motion(
        &mut self,
        component: ComponentId,
        arm: Option<ArmId>,
        parts: &[MadeMotionPart<'_>],
        definition: u32,
        targets: &[MotionTarget],
        inputs: &[(&str, u32)],
        has_events: bool,
    ) -> MotionId {
        self.motion_with_triggers(component, arm, parts, definition, targets, inputs, &[], has_events)
    }

    /// Like [`Builder::motion`], with trigger bindings `(object, trigger_name, part_pos)`.
    #[allow(clippy::too_many_arguments)]
    pub fn motion_with_triggers(
        &mut self,
        component: ComponentId,
        arm: Option<ArmId>,
        parts: &[MadeMotionPart<'_>],
        definition: u32,
        targets: &[MotionTarget],
        inputs: &[(&str, u32)],
        triggers: &[(ObjectId, &str, u32)],
        has_events: bool,
    ) -> MotionId {
        let id = MotionId(number_of(self.t.motions.len()));
        let first_part = number_of(self.t.motion_parts.len());
        for part in parts {
            let start = number_of(self.t.motion_constants.len());
            self.t.motion_constants.extend(part.constants.iter().map(|(property, value)| ConstantRow {
                property: *property,
                value: value.clone(),
            }));
            self.t.motion_parts.push(MotionPartRow {
                kind: part.kind,
                constants: Rows::new(start, number_of(part.constants.len())),
            });
        }
        let first_target = number_of(self.t.motion_targets.len());
        self.t.motion_targets.extend(targets.iter().copied().map(|target| MotionTargetRow { target }));
        let first_input = number_of(self.t.motion_inputs.len());
        for (name, part_pos) in inputs {
            let name_id = self.string(name);
            let local_offset = self
                .part(component)
                .and_then(|p| p.inputs.iter().position(|row| row.input == name_id))
                .map_or(u32::MAX, number_of);
            self.t.motion_inputs.push(MotionInputRow {
                input: InputId(local_offset),
                part: *part_pos,
            });
        }
        let first_trigger = number_of(self.t.motion_triggers.len());
        for (object, name, part_pos) in triggers {
            let trigger = self.string(name);
            self.t.motion_triggers.push(MotionTriggerRow {
                object: *object,
                trigger,
                part: *part_pos,
            });
        }
        self.t.motions.push(MotionRow {
            component,
            arm,
            parts: Rows::new(first_part, number_of(parts.len())),
            definition,
            targets: Rows::new(first_target, number_of(targets.len())),
            inputs: Rows::new(first_input, number_of(inputs.len())),
            triggers: Rows::new(first_trigger, number_of(triggers.len())),
            has_events,
        });
        id
    }

    /// Where the content of `region`'s created arms sits in its holder.
    pub fn seat(&mut self, region: RegionId, seat: Seat) {
        if let Some(row) = self.t.regions.get_mut(region.index()) {
            row.seat = Some(seat);
        }
    }

    /// A binding of an object an element makes, written by the machine
    /// when its inputs change, to each of `targets`.
    pub fn bind_made(&mut self, component: ComponentId, object: ObjectId, key: &str, targets: &[MadeTarget], value: impl FnOnce(&mut Emitter)) {
        self.binding(component, object, key, When::Changes, value);
        if let Some(part) = self.part(component) {
            let binding = number_of(part.bindings.len().saturating_sub(1));
            part.targets.extend(targets.iter().map(|target| (binding, *target)));
        }
    }

    /// More targets of the binding of `key` on `object` of `component`,
    /// written already: made objects it writes besides what it writes now
    /// (a made text that follows a `color` or a text size worked out
    /// outside it, [`BindingTargetRow`]). False when the component has no
    /// such binding.
    pub fn made_targets(&mut self, component: ComponentId, object: ObjectId, key: &str, targets: &[MadeTarget]) -> bool {
        let key = self.string(key);
        let Some(part) = self.part(component) else { return false };
        let Some(binding) = part.bindings.iter().position(|row| row.object == object && row.key == key) else {
            return false;
        };
        let binding = number_of(binding);
        part.targets.extend(targets.iter().map(|target| (binding, *target)));
        true
    }

    /// A constant engine property a placed arm gives an object of one of its
    /// shown component's top-level root elements (`site_constants`). Packed
    /// in arm order by `finish`.
    pub fn site_constant(&mut self, arm: ArmId, root: u32, position: u32, property: u16, value: EngineValue) {
        self.site_constants.push((arm, SiteConstantRow { root, position, property, value }));
    }

    /// An exit animation played when the made root element `element` is
    /// dropped: `objects` are created parentless in order on the owning
    /// artboard, `definition` is the position of the `LinearAnimation` among
    /// `objects`, and `targets` are the made objects its `KeyedObject` rows
    /// index in slot order. Packed in element order by `finish`.
    pub fn exit_animation(&mut self, element: ElementId, definition: u32, objects: Vec<ExitObject>, targets: Vec<ExitTargetRow>) {
        self.exit_animations.push(StagedExit { element, definition, objects, targets });
    }

    /// A binding of a parent component that writes engine properties of
    /// placed child components' root objects (`site_targets`), written by
    /// the machine when its inputs change.
    pub fn bind_site(&mut self, component: ComponentId, object: ObjectId, key: &str, targets: &[SiteTarget], value: impl FnOnce(&mut Emitter)) {
        self.binding(component, object, key, When::Changes, value);
        if let Some(part) = self.part(component) {
            let binding = number_of(part.bindings.len().saturating_sub(1));
            part.site_targets.extend(targets.iter().map(|target| (binding, *target)));
        }
    }

    /// More use-site targets of the binding of `key` on `object` of
    /// `component`, written already ([`SiteTargetRow`]). False when the
    /// component has no such binding.
    pub fn site_targets(&mut self, component: ComponentId, object: ObjectId, key: &str, targets: &[SiteTarget]) -> bool {
        let key = self.string(key);
        let Some(part) = self.part(component) else { return false };
        let Some(binding) = part.bindings.iter().position(|row| row.object == object && row.key == key) else {
            return false;
        };
        let binding = number_of(binding);
        part.site_targets.extend(targets.iter().map(|target| (binding, *target)));
        true
    }

    /// Registers a static `shared-element=` row on `row.component`.
    pub fn shared_element_static(&mut self, row: crate::scene::SharedElementRow) -> bool {
        let Some(part) = self.part(row.component) else { return false };
        part.shared_elements.push((None, row));
        true
    }

    /// Registers a dynamically bound `shared-element=` row on `component`,
    /// linking it to the already-emitted binding `(object, key_name)` whose
    /// local index is resolved to a global [`BindingId`] during [`Self::finish`].
    pub fn shared_element_bound(
        &mut self,
        component: ComponentId,
        object: ObjectId,
        key_name: &str,
        row: crate::scene::SharedElementRow,
    ) -> bool {
        let key_str = self.string(key_name);
        let Some(part) = self.part(component) else { return false };
        let Some(binding) = part.bindings.iter().position(|b| b.object == object && b.key == key_str) else {
            return false;
        };
        part.shared_elements.push((Some(number_of(binding)), row));
        true
    }

    /// Add a face table (`faces` and `face_slots`) for a command-route
    /// `ValueKind::Face` target and return its index in `faces`.
    pub fn face(&mut self, slots: &[FaceSlot]) -> u32 {
        let start = number_of(self.t.face_slots.len());
        self.t.face_slots.extend(slots.iter().map(|slot| FaceSlotRow {
            weights: slot.weights,
            italic: slot.italic,
            asset: slot.asset,
        }));
        let table = number_of(self.t.faces.len());
        self.t.faces.push(FaceRow { slots: Rows::new(start, number_of(slots.len())) });
        table
    }

    /// `object` of `component` sits beneath `arm`, the nearest arm of an
    /// `if` or `match` above it: while that arm is not showing, the machine
    /// works out nothing that names the object. An object an arm shows is
    /// already beneath that arm ([`Builder::region`]). `finish` puts the
    /// rows in the loader's order.
    pub fn under(&mut self, component: ComponentId, object: ObjectId, arm: ArmId) {
        self.t.object_arms.push(ObjectArmRow { component, object, arm });
    }

    /// The arm at `position` of `region`, once the region is added.
    pub fn arm_of(&self, region: RegionId, position: u32) -> Option<ArmId> {
        self.t.arm_at(region, position)
    }

    /// An animator or script input of `object`, handed an expression over
    /// the component's own slots and props.
    pub fn input(&mut self, component: ComponentId, object: ObjectId, input: &str, ty: TypeId, value: impl FnOnce(&mut Emitter)) {
        let input = self.string(input);
        let value = self.body(|e| {
            value(e);
            e.ret();
        });
        if let Some(part) = self.part(component) {
            part.inputs.push(InputRow {
                component,
                object,
                input,
                ty,
                value,
            });
        }
    }

    /// An engine event `event` on `object` of `component`, carrying values
    /// of these types, that does `does` with one argument per body, as
    /// [`Builder::on`]. A component's engine events are rows next to each
    /// other, so they are added one component at a time.
    pub fn engine_event(
        &mut self,
        component: ComponentId,
        object: ObjectId,
        event: &str,
        values: &[(&str, TypeId)],
        does: Does,
        arguments: &[&dyn Fn(&mut Emitter)],
    ) -> EngineEventId {
        let id = EngineEventId(number_of(self.t.engine_events.len()));
        let event = self.string(event);
        let values = self.shape(values);
        let start = number_of(self.t.event_arguments.len());
        for argument in arguments {
            let body = self.body(|e| {
                argument(e);
                e.ret();
            });
            self.t.event_arguments.push(EventArgumentRow { event: id, body });
        }
        let arguments: Rows<EventArgumentId> = Rows::new(start, number_of(arguments.len()));
        self.t.engine_events.push(EngineEventRow {
            component,
            object,
            event,
            values,
            does,
            arguments,
        });
        if let Some(row) = self.t.components.get_mut(component.index()) {
            extend(&mut row.engine_events, id.0);
        }
        id
    }

    pub fn route(&mut self, name: &str, component: ComponentId, presentation: Presentation) -> RouteId {
        let name = self.string(name);
        self.t.routes.push(RouteRow {
            name,
            component,
            presentation,
            close: None,
            props: Rows::empty(),
        });
        RouteId(number_of(self.t.routes.len().saturating_sub(1)))
    }

    /// What `route` gives a value prop of its component: an expression over
    /// the root's state and what is known.
    pub fn fill_value(&mut self, route: RouteId, prop: u16, value: impl FnOnce(&mut Emitter)) -> &mut Builder {
        let code = self.body(|e| {
            value(e);
            e.ret();
        });
        self.fills.push((route, prop, Fill::Value(code)));
        self
    }

    /// What `route` gives an action prop of its component: a root action,
    /// with these constants as its first arguments.
    pub fn fill_action(&mut self, route: RouteId, prop: u16, action: ActionId, leading: &[Value]) -> &mut Builder {
        let start = number_of(self.t.data.len());
        self.t.data.extend(leading.iter().cloned());
        let leading: Rows<DataId> = Rows::new(start, number_of(leading.len()));
        self.fills.push((route, prop, Fill::Action { action, leading }));
        self
    }

    /// The router: a root slot named `name`, in the record, starting as the
    /// empty stack, with the router's shape. A plan has one router or
    /// routes, never both.
    pub fn router(&mut self, name: &str) -> SlotId {
        let (ty, _) = self.router_types();
        let slot = self.slot(name, ty, |e| {
            e.raw(Instr::Router(RouterOp::New));
        });
        // Its location type, if the plan names one, is written by `finish`.
        self.t.router = Some(Router {
            slot,
            location: None,
            notfound: None,
            navigate: None,
        });
        slot
    }

    /// `route` is the router's `notfound` row: the row an address that
    /// matches no route's path names. The loader holds it to a row whose
    /// path takes no parameters. Call after [`Builder::router`].
    pub fn router_notfound(&mut self, route: StackRouteId) -> &mut Builder {
        if let Some(router) = self.t.router.as_mut() {
            router.notfound = Some(route);
        }
        self
    }

    /// `entry` is the `on` line that hears the event an address raises: the
    /// loader holds it to an entry whose trigger is an event and whose
    /// action takes exactly one value, of the type
    /// [`Builder::location_type`] makes. Call after [`Builder::router`].
    pub fn router_navigate(&mut self, entry: EntryId) -> &mut Builder {
        if let Some(router) = self.t.router.as_mut() {
            router.navigate = Some(entry);
        }
        self
    }

    /// The type of a location: a route, its parameter values and the
    /// query, which `path` makes and the event an address raises carries.
    /// Made once, by the first call; [`Builder::finish`] names it on the
    /// router's row, so a plan that never asks for it names none. The one
    /// place a plan's location type is made.
    pub fn location_type(&mut self) -> TypeId {
        if let Some(ty) = self.location_type {
            return ty;
        }
        let number = self.number();
        let text = self.text();
        let texts = self.list(text);
        let ty = self.shape(&[("route", number), ("params", texts), ("query", text)]);
        self.location_type = Some(ty);
        ty
    }

    /// The router's type and the type of one of its entries: what a prop,
    /// a parameter or an own slot handed a router or an entry is declared
    /// with. Made once, by the first call or by [`Builder::router`].
    pub fn router_types(&mut self) -> (TypeId, TypeId) {
        if let Some(types) = self.router_types {
            return types;
        }
        let number = self.number();
        let text = self.text();
        let texts = self.list(text);
        let entry = self.shape(&[("id", number), ("route", number), ("params", texts), ("query", text)]);
        let entries = self.list(entry);
        let ty = self.shape(&[("entries", entries), ("next", number)]);
        self.router_types = Some((ty, entry));
        (ty, entry)
    }

    /// A route of the router named `name`, with its path as written and its
    /// parameters' names in path order, shown by `component` with this
    /// presentation. No detents and an unsaid swipe until
    /// [`Builder::detent`] and [`Builder::swipe`] say otherwise.
    pub fn stack_route(
        &mut self,
        name: &str,
        path: &str,
        params: &[&str],
        component: ComponentId,
        presentation: Presentation,
    ) -> StackRouteId {
        let name = self.string(name);
        let path = self.string(path);
        self.t.stack_routes.push(StackRouteRow {
            name,
            path,
            params: Rows::empty(),
            component,
            presentation,
            detents: Rows::empty(),
            swipe: Swipe::Unsaid,
            props: Rows::empty(),
            parent: None,
            fills: Vec::new(),
            presentationend: None,
            timing: None,
            surface: RouteSurface::Default,
        });
        self.stack_parts.push((params.iter().map(|p| (*p).to_owned()).collect(), Vec::new()));
        StackRouteId(number_of(self.t.stack_routes.len().saturating_sub(1)))
    }

    /// Sets which surface renders `route` (`default` or `web`).
    pub fn stack_route_surface(&mut self, route: StackRouteId, surface: RouteSurface) -> &mut Builder {
        if let Some(row) = self.t.stack_routes.get_mut(route.index()) {
            row.surface = surface;
        }
        self
    }

    /// The action run when a `custom` or `fade` presentation entering `route` lands.
    pub fn stack_route_presentationend(&mut self, route: StackRouteId, action: ActionId) -> &mut Builder {
        if let Some(row) = self.t.stack_routes.get_mut(route.index()) {
            row.presentationend = Some(action);
        }
        self
    }

    /// Explicit enter/exit timing for a `custom` or `fade` presentation on `route`.
    pub fn stack_route_timing(&mut self, route: StackRouteId, timing: crate::scene::PresentationTiming) -> &mut Builder {
        if let Some(row) = self.t.stack_routes.get_mut(route.index()) {
            row.timing = Some(timing);
        }
        self
    }

    /// `route` nested under `parent`: `open` of a place of `route` puts
    /// `parent`'s page beneath it. `fills` holds, for each parameter of
    /// `parent` in its order, the position among `route`'s own parameters
    /// of the one that fills it. The loader holds `parent` to be an earlier
    /// row and `fills` to name one of `route`'s parameters for each of
    /// `parent`'s; it compares no names.
    pub fn stack_route_parent(&mut self, route: StackRouteId, parent: StackRouteId, fills: &[u8]) -> &mut Builder {
        if let Some(row) = self.t.stack_routes.get_mut(route.index()) {
            row.parent = Some(parent);
            row.fills = fills.to_vec();
        }
        self
    }

    /// One more detent of `route`, after any it has.
    pub fn detent(&mut self, route: StackRouteId, detent: Detent) -> &mut Builder {
        if let Some((_, detents)) = self.stack_parts.get_mut(route.index()) {
            detents.push(detent);
        }
        self
    }

    /// What a swipe down on `route`'s sheet does.
    pub fn swipe(&mut self, route: StackRouteId, swipe: Swipe) -> &mut Builder {
        if let Some(row) = self.t.stack_routes.get_mut(route.index()) {
            row.swipe = swipe;
        }
        self
    }

    /// The swipe of `route` presses the control with this id (defaulting to
    /// `SwipeMode::ContentLeft`).
    pub fn swipe_control(&mut self, route: StackRouteId, control: &str) -> &mut Builder {
        self.swipe_control_with_mode(route, control, crate::flow::SwipeMode::ContentLeft)
    }

    /// The swipe of `route` presses the control with this id using the given
    /// gesture mode.
    pub fn swipe_control_with_mode(
        &mut self,
        route: StackRouteId,
        control: &str,
        mode: crate::flow::SwipeMode,
    ) -> &mut Builder {
        let control = self.string(control);
        self.swipe(route, Swipe::Control { id: control, mode })
    }

    /// A control a swipe presses on `component`'s pages: its element of
    /// this `id`, the object `object`, whose press runs `handler`, on each
    /// side of a view `if` in `sides` (its region and the arm that shows it,
    /// outermost first), and when it takes no press.
    pub fn swipe_press(
        &mut self,
        component: ComponentId,
        id: &str,
        object: ObjectId,
        handler: HandlerId,
        sides: &[(RegionId, u32)],
        disabled: PressDisabled,
    ) -> SwipeControlId {
        let id = self.string(id);
        let control = SwipeControlId(number_of(self.t.swipe_controls.len()));
        let start = number_of(self.t.swipe_sides.len());
        for (region, arm) in sides {
            self.t.swipe_sides.push(SwipeSideRow { control, region: *region, arm: *arm });
        }
        let disabled = match disabled {
            PressDisabled::Never => SwipeDisabled::Never,
            PressDisabled::Always => SwipeDisabled::Always,
            PressDisabled::Bound => {
                self.bound_presses.push(control);
                SwipeDisabled::Bound(BindingId(u32::MAX))
            }
        };
        self.t.swipe_controls.push(SwipeControlRow {
            component,
            id,
            object,
            handler,
            sides: Rows::<SwipeSideId>::new(start, number_of(sides.len())),
            disabled,
        });
        control
    }

    /// An `input` of `component`, the object `object`, that a phone host
    /// draws as the platform's own field: its `type`, as [`IslandRow::input_kind`]
    /// numbers it, and its `maxlength`.
    pub fn island(&mut self, component: ComponentId, object: ObjectId, input_kind: u8, maxlength: u32) -> &mut Builder {
        self.island_control(component, object, IslandRow::CONTROL_INPUT, IslandRow::APPEARANCE_PLATFORM, input_kind, maxlength)
    }

    /// A control row of `component` on `object` with explicit `control_kind`,
    /// `appearance`, `input_kind`, and `maxlength`.
    pub fn island_control(
        &mut self,
        component: ComponentId,
        object: ObjectId,
        control_kind: u8,
        appearance: u8,
        input_kind: u8,
        maxlength: u32,
    ) -> &mut Builder {
        self.t.islands.push(IslandRow {
            component,
            object,
            control_kind,
            appearance,
            input_kind,
            maxlength,
            autofocus: false,
            autocomplete: 0,
            return_key: 0,
        });
        self
    }

    /// An `input` control row of `component` on `object` with full keyboard
    /// metadata (`appearance`, `input_kind`, `maxlength`, `autofocus`,
    /// `autocomplete`, `return_key`).
    #[allow(clippy::too_many_arguments)]
    pub fn island_input(
        &mut self,
        component: ComponentId,
        object: ObjectId,
        appearance: u8,
        input_kind: u8,
        maxlength: u32,
        autofocus: bool,
        autocomplete: u8,
        return_key: u8,
    ) -> &mut Builder {
        self.t.islands.push(IslandRow {
            component,
            object,
            control_kind: IslandRow::CONTROL_INPUT,
            appearance,
            input_kind,
            maxlength,
            autofocus,
            autocomplete,
            return_key,
        });
        self
    }

    /// Declares an anchor element (`anchor="--name"`) on `object` of `component`.
    pub fn anchor(&mut self, component: ComponentId, object: ObjectId, name: &str) -> &mut Builder {
        let name_id = self.string(name);
        self.t.anchors.push(AnchorRow {
            component,
            object,
            name: name_id,
        });
        self
    }

    /// Declares an anchored `overlay` element on `object` of `component`.
    #[allow(clippy::too_many_arguments)]
    pub fn overlay(
        &mut self,
        component: ComponentId,
        object: ObjectId,
        anchor: ObjectId,
        anchor_name: &str,
        placement: OverlayPlacement,
        offset: f32,
        flip: bool,
        trap_focus: bool,
        dismiss: Option<HandlerId>,
    ) -> &mut Builder {
        let anchor_name_id = self.string(anchor_name);
        self.t.overlays.push(OverlayRow {
            component,
            object,
            anchor,
            anchor_name: anchor_name_id,
            placement,
            offset,
            flip,
            trap_focus,
            dismiss,
        });
        self
    }

    /// What `route`'s row gives a value prop of its component: an
    /// expression over the root's state and what is known, with the entry
    /// it is worked out for as parameter 0.
    pub fn stack_fill_value(&mut self, route: StackRouteId, prop: u16, value: impl FnOnce(&mut Emitter)) -> &mut Builder {
        let code = self.body(|e| {
            value(e);
            e.ret();
        });
        self.stack_fills.push((route, prop, Fill::Value(code)));
        self
    }

    /// What `route`'s row gives an action prop of its component: a root
    /// action, with these constants as its first arguments.
    pub fn stack_fill_action(&mut self, route: StackRouteId, prop: u16, action: ActionId, leading: &[Value]) -> &mut Builder {
        let start = number_of(self.t.data.len());
        self.t.data.extend(leading.iter().cloned());
        let leading: Rows<DataId> = Rows::new(start, number_of(leading.len()));
        self.stack_fills.push((route, prop, Fill::Action { action, leading }));
        self
    }

    /// The action a `closed` of `route` runs once the component has left.
    pub fn on_close(&mut self, route: RouteId, action: ActionId) -> &mut Builder {
        if let Some(row) = self.t.routes.get_mut(route.index()) {
            row.close = Some(action);
        }
        self
    }

    /// A told declaration with these parameters, its place `place`: no
    /// answer type, so it is written to the record when it is sent. The
    /// app answers it; [`Builder::answered_by`] says another.
    pub fn declare_told(&mut self, name: &str, params: &[(&str, TypeId)], place: Place) -> ExternId {
        let id = ExternId(number_of(self.t.externs.len()));
        let name = self.string(name);
        let params = self.shape(params);
        self.t.externs.push(ExternRow {
            name,
            params,
            place,
            answer: None,
            source: false,
            by: AnsweredBy::App,
        });
        id
    }

    /// An extern with these parameters, running in `place`, answered with
    /// a value of the shape `answer` or a failure. It is sent into a
    /// mutation of that type. The app answers it; [`Builder::answered_by`]
    /// says another.
    pub fn declare_answered(&mut self, name: &str, params: &[(&str, TypeId)], place: Place, answer: TypeId) -> ExternId {
        let id = ExternId(number_of(self.t.externs.len()));
        let name = self.string(name);
        let params = self.shape(params);
        self.t.externs.push(ExternRow {
            name,
            params,
            place,
            answer: Some(answer),
            source: false,
            by: AnsweredBy::App,
        });
        id
    }

    /// A source with these parameters, running in `place`, answered with a
    /// value of type `answer` or a failure. Only a read asks it. The app
    /// answers it; [`Builder::answered_by`] says another.
    pub fn declare_source(&mut self, name: &str, params: &[(&str, TypeId)], place: Place, answer: TypeId) -> ExternId {
        self.source_row(name, params, place, Some(answer))
    }

    /// A source that does not say what it answers: each read of it says
    /// ([`Builder::read_answer`]).
    pub fn declare_untyped_source(&mut self, name: &str, params: &[(&str, TypeId)], place: Place) -> ExternId {
        self.source_row(name, params, place, None)
    }

    fn source_row(&mut self, name: &str, params: &[(&str, TypeId)], place: Place, answer: Option<TypeId>) -> ExternId {
        let id = ExternId(number_of(self.t.externs.len()));
        let name = self.string(name);
        let params = self.shape(params);
        self.t.externs.push(ExternRow {
            name,
            params,
            place,
            answer,
            source: true,
            by: AnsweredBy::App,
        });
        id
    }

    /// Who answers the declaration `ext`, as given.
    pub fn answered_by(&mut self, ext: ExternId, by: AnsweredBy) -> &mut Builder {
        if let Some(row) = self.t.externs.get_mut(ext.index()) {
            row.by = by;
        }
        self
    }

    /// The declaration `ext` is a library's Nuxie ships, the one a `use`
    /// names by `path`.
    pub fn answered_by_library(&mut self, ext: ExternId, path: &str) -> &mut Builder {
        let path = self.string(path);
        self.answered_by(ext, AnsweredBy::Library(path))
    }

    /// The declaration `ext` is answered by an App Tool backend function
    /// (`needs cloud, functions.<tool>.<function>`).
    pub fn answered_by_function(&mut self, ext: ExternId, tool: &str, function: &str) -> &mut Builder {
        let tool = self.string(tool);
        let function = self.string(function);
        self.answered_by(ext, AnsweredBy::Function { tool, function })
    }

    /// A read of `source`, its arguments the `count` values `arguments`
    /// pushes, in the order of the source's parameters.
    pub fn read(&mut self, name: &str, source: ExternId, count: u16, arguments: impl FnOnce(&mut Emitter)) -> ReadId {
        let read = self.read_row(name, source);
        self.read_arguments(read, count, arguments);
        read
    }

    /// A read of `source` whose arguments are given later
    /// ([`Self::read_arguments`]), so code written before them may read it
    /// and they may read what is written after it. It is worked out after
    /// the derives made before it ([`Self::read_position`] moves it).
    pub fn read_row(&mut self, name: &str, source: ExternId) -> ReadId {
        let name = self.string(name);
        let position = number_of(self.t.derives.len());
        self.t.reads.push(ReadRow {
            name,
            source,
            arguments: Code {
                start: 0,
                len: 0,
                locals: 0,
            },
            when: None,
            position,
            transient: false,
            answer: None,
            retry: None,
        });
        ReadId(number_of(self.t.reads.len().saturating_sub(1)))
    }

    /// The read is worked out after the first `position` derives.
    pub fn read_position(&mut self, read: ReadId, position: u32) -> &mut Builder {
        if let Some(row) = self.t.reads.get_mut(read.index()) {
            row.position = position;
        }
        self
    }

    /// The read's arguments: the `count` values `arguments` pushes, in the
    /// order of the source's parameters.
    pub fn read_arguments(&mut self, read: ReadId, count: u16, arguments: impl FnOnce(&mut Emitter)) -> &mut Builder {
        let code = self.body(|e| {
            arguments(e);
            e.record(count).ret();
        });
        if let Some(row) = self.t.reads.get_mut(read.index()) {
            row.arguments = code;
        }
        self
    }

    /// The read asks only while `when`, a boolean, holds.
    pub fn read_when(&mut self, read: ReadId, when: impl FnOnce(&mut Emitter)) -> &mut Builder {
        let code = self.body(|e| {
            when(e);
            e.ret();
        });
        if let Some(row) = self.t.reads.get_mut(read.index()) {
            row.when = Some(code);
        }
        self
    }

    /// The type of the read's answer, for a read of a source that declares
    /// none.
    pub fn read_answer(&mut self, read: ReadId, ty: TypeId) -> &mut Builder {
        if let Some(row) = self.t.reads.get_mut(read.index()) {
            row.answer = Some(ty);
        }
        self
    }

    /// The read's answer is kept off the client between launches.
    pub fn read_transient(&mut self, read: ReadId) -> &mut Builder {
        if let Some(row) = self.t.reads.get_mut(read.index()) {
            row.transient = true;
        }
        self
    }

    /// Declarative backoff retry policy for transient failures on `read`.
    pub fn read_retry(&mut self, read: ReadId, retry: ReadRetry) -> &mut Builder {
        if let Some(row) = self.t.reads.get_mut(read.index()) {
            row.retry = Some(retry);
        }
        self
    }

    /// The read is one the server makes ahead of time: a row of `prepared`
    /// naming it. The rows are in the order they are made, so the reads are
    /// listed in their own order.
    pub fn prepare(&mut self, read: ReadId) -> PreparedId {
        self.t.prepared.push(PreparedRow { read });
        PreparedId(number_of(self.t.prepared.len().saturating_sub(1)))
    }

    /// A mutation of the shape `ty`, with `mode`, running `then` once each
    /// time an answer lands.
    pub fn mutation(&mut self, name: &str, ty: TypeId, mode: Mode, then: Option<ActionId>) -> MutationId {
        self.mutation_with_handlers(name, ty, mode, then, false, None, false)
    }

    /// A mutation with full `then` / `else` handler and payload binding flags.
    #[allow(clippy::too_many_arguments)]
    pub fn mutation_with_handlers(
        &mut self,
        name: &str,
        ty: TypeId,
        mode: Mode,
        then: Option<ActionId>,
        then_takes_value: bool,
        else_action: Option<ActionId>,
        else_takes_failure: bool,
    ) -> MutationId {
        let name = self.string(name);
        self.t.mutations.push(MutationRow {
            name,
            ty,
            mode,
            then,
            then_takes_value,
            else_action,
            else_takes_failure,
            refreshes: Rows::empty(),
        });
        MutationId(number_of(self.t.mutations.len().saturating_sub(1)))
    }

    /// The reads `mutation` asks again each time an answer lands, replacing
    /// any it had: sorted, a read named twice once. The rows it had leave
    /// the table, and every other mutation's rows move up with them, so
    /// each row stays its own mutation's.
    pub fn refreshes(&mut self, mutation: MutationId, reads: &[ReadId]) -> &mut Builder {
        let mut reads = reads.to_vec();
        reads.sort_unstable();
        reads.dedup();
        let had = self.t.mutations.get(mutation.index()).map(|row| row.refreshes);
        if let Some(had) = had.filter(|had| had.len > 0) {
            let from = had.start as usize;
            let to = from.saturating_add(had.len as usize).min(self.t.refreshes.len());
            self.t.refreshes.drain(from.min(to)..to);
            for row in &mut self.t.mutations {
                if row.refreshes.len > 0 && row.refreshes.start > had.start {
                    row.refreshes.start = row.refreshes.start.saturating_sub(had.len);
                }
            }
            if let Some(row) = self.t.mutations.get_mut(mutation.index()) {
                row.refreshes = Rows::empty();
            }
        }
        let start = number_of(self.t.refreshes.len());
        for read in &reads {
            self.t.refreshes.push(RefreshRow { mutation, read: *read });
        }
        if let Some(row) = self.t.mutations.get_mut(mutation.index()) {
            row.refreshes = Rows::new(start, number_of(reads.len()));
        }
        self
    }

    /// The `Failure` shape: `code`, an enum of the failure codes, then
    /// `reason` and `message`, both text.
    pub fn failure_type(&mut self) -> TypeId {
        let code = self.enumeration(&FAILURE_CODES);
        let text = self.text();
        self.shape(&[("code", code), ("reason", text), ("message", text)])
    }

    /// A handler for the engine event `event` on `component`, carrying values
    /// of these types, that runs the root action `action` with one argument
    /// per body. Each argument body is an expression; it reads the event's
    /// values as parameters. A shorthand: it adds an object named after the
    /// event and an action prop taking the action's parameters, which every
    /// route of the component fills with `action`, unless one fills it
    /// itself.
    pub fn handler(
        &mut self,
        component: ComponentId,
        event: &str,
        values: &[(&str, TypeId)],
        action: ActionId,
        arguments: &[&dyn Fn(&mut Emitter)],
    ) -> HandlerId {
        let object = self.object(component, event);
        let params = self.t.actions.get(action.index()).map_or(TypeId(u32::MAX), |row| row.params);
        let prop = self.prop(component, event, PropType::Action(params));
        if let Some(part) = self.part(component) {
            part.filled.push((prop, action));
        }
        self.on(component, object, event, values, Does::Prop(prop), arguments)
    }

    /// A handler for the engine event `event` on `object` of `component`,
    /// carrying values of these types, that does `does` with one argument
    /// per body. Each argument body is an expression over the component's
    /// slots and props; it reads the event's values as parameters.
    pub fn on(
        &mut self,
        component: ComponentId,
        object: ObjectId,
        event: &str,
        values: &[(&str, TypeId)],
        does: Does,
        arguments: &[&dyn Fn(&mut Emitter)],
    ) -> HandlerId {
        let id = HandlerId(number_of(self.t.handlers.len()));
        let event = self.string(event);
        let values = self.shape(values);
        let start = number_of(self.t.arguments.len());
        for argument in arguments {
            let body = self.body(|e| {
                argument(e);
                e.ret();
            });
            self.t.arguments.push(ArgumentRow { handler: id, body });
        }
        let arguments: Rows<ArgumentId> = Rows::new(start, number_of(arguments.len()));
        self.t.handlers.push(HandlerRow {
            component,
            object,
            event,
            values,
            does,
            arguments,
        });
        id
    }

    /// An entry whose `do` runs `action`, with these exit conditions. It
    /// starts on the client, `on api`, with no `if`, every time, and no
    /// goals, until said otherwise.
    pub fn entry(&mut self, action: ActionId, exits: &[&dyn Fn(&mut Emitter)]) -> EntryId {
        let id = EntryId(number_of(self.t.entries.len()));
        let start = number_of(self.t.exits.len());
        for condition in exits {
            let condition = self.body(|e| {
                condition(e);
                e.ret();
            });
            self.t.exits.push(ExitRow { entry: id, condition });
        }
        let exits: Rows<ExitId> = Rows::new(start, number_of(exits.len()));
        self.t.entries.push(EntryRow {
            starts: Place::Client,
            on: On::Api,
            if_: None,
            frequency: Frequency::Always,
            action,
            exits,
            within: None,
            else_: None,
            answers: None,
            wait_reads: Rows::empty(),
            entry_surface: EntrySurface::Client,
        });
        id
    }

    /// Client reads that `entry` waits for before starting (`UNIV-6488`),
    /// replacing any it had: sorted, deduplicated.
    pub fn entry_wait_reads(&mut self, entry: EntryId, reads: &[ReadId]) -> &mut Builder {
        let mut reads = reads.to_vec();
        reads.sort_unstable();
        reads.dedup();
        let had = self.t.entries.get(entry.index()).map(|row| row.wait_reads);
        if let Some(had) = had.filter(|had| had.len > 0) {
            let from = had.start as usize;
            let to = from.saturating_add(had.len as usize).min(self.t.entry_wait_reads.len());
            self.t.entry_wait_reads.drain(from.min(to)..to);
            for row in &mut self.t.entries {
                if row.wait_reads.len > 0 && row.wait_reads.start > had.start {
                    row.wait_reads.start = row.wait_reads.start.saturating_sub(had.len);
                }
            }
            if let Some(row) = self.t.entries.get_mut(entry.index()) {
                row.wait_reads = Rows::empty();
            }
        }
        let start = number_of(self.t.entry_wait_reads.len());
        for read in &reads {
            self.t.entry_wait_reads.push(EntryWaitReadRow { entry, read: *read });
        }
        if let Some(row) = self.t.entries.get_mut(entry.index()) {
            row.wait_reads = Rows::new(start, number_of(reads.len()));
        }
        self
    }

    /// A server program's entry for the send `send`: a call's record starts
    /// on the server `on api` and runs `action`, whose parameters are the
    /// send's; with `answer`, a shape, it ends by answering one of it.
    pub fn answering(&mut self, send: &str, answer: Option<TypeId>, action: ActionId) -> EntryId {
        let id = self.entry(action, &[]);
        let send = self.string(send);
        if let Some(row) = self.t.entries.get_mut(id.index()) {
            row.starts = Place::Server;
            row.entry_surface = EntrySurface::Server;
            row.answers = Some(Answers { send, answer });
        }
        id
    }

    /// Set or clear the send an entry answers, as given.
    pub fn entry_answers(&mut self, entry: EntryId, answers: Option<Answers>) -> &mut Builder {
        if let Some(row) = self.t.entries.get_mut(entry.index()) {
            row.answers = answers;
        }
        self
    }

    /// The side that starts an entry, and its `on`: an event, a fact, the
    /// API, or `Rest`, a root task's `when` come true with no record.
    pub fn entry_on(&mut self, entry: EntryId, starts: Place, on: On) -> &mut Builder {
        if let Some(row) = self.t.entries.get_mut(entry.index()) {
            row.starts = starts;
            row.entry_surface = match starts {
                Place::Client => EntrySurface::Client,
                Place::Server => EntrySurface::Server,
            };
            row.on = on;
        }
        self
    }

    /// Sets which surface triggers `entry` (`client`, `server`, or `web`).
    pub fn entry_surface(&mut self, entry: EntryId, surface: EntrySurface) -> &mut Builder {
        if let Some(row) = self.t.entries.get_mut(entry.index()) {
            row.entry_surface = surface;
        }
        self
    }

    /// An entry's `on event "name"`, started by `starts`.
    pub fn entry_on_event(&mut self, entry: EntryId, starts: Place, name: &str) -> &mut Builder {
        let name = self.string(name);
        self.entry_on(entry, starts, On::Event(name))
    }

    /// An entry's `if`, a `return` added.
    pub fn entry_if(&mut self, entry: EntryId, condition: impl FnOnce(&mut Emitter)) -> &mut Builder {
        let code = self.body(|e| {
            condition(e);
            e.ret();
        });
        if let Some(row) = self.t.entries.get_mut(entry.index()) {
            row.if_ = Some(code);
        }
        self
    }

    /// How often an entry may start.
    pub fn entry_frequency(&mut self, entry: EntryId, frequency: Frequency) -> &mut Builder {
        if let Some(row) = self.t.entries.get_mut(entry.index()) {
            row.frequency = frequency;
        }
        self
    }

    /// The Experience's goal: the event name and its time limit in
    /// milliseconds.
    pub fn goal(&mut self, event: &str, within_ms: i64) -> &mut Builder {
        let event = self.string(event);
        self.t.goal = Some(PlanGoal { event, within_ms });
        self
    }

    /// Sets the root's `on` event subscriptions carried in the plan.
    pub fn set_hearings(&mut self, hearings: Vec<crate::scene::Hearing>) -> &mut Builder {
        self.t.hearings = hearings;
        self
    }

    /// Sets the scene asset manifest carried in the plan.
    pub fn set_assets(&mut self, assets: Vec<crate::scene::SceneAsset>) -> &mut Builder {
        self.t.assets = assets;
        self
    }

    /// Sets per-component transition metadata (`fade` and `custom` timing),
    /// sorting transitions by component id.
    pub fn set_transitions(&mut self, mut transitions: Vec<crate::scene::ComponentTransition>) -> &mut Builder {
        transitions.sort_by_key(|one| one.component);
        self.t.transitions = transitions;
        self
    }

    /// Sets dynamic `shared-element=` declarations across components, sorted
    /// stably by component id.
    pub fn set_shared_elements(&mut self, mut shared_elements: Vec<crate::scene::SharedElementRow>) -> &mut Builder {
        shared_elements.sort_by_key(|one| one.component);
        self.t.shared_elements = shared_elements;
        self
    }

    /// The `within` of an entry's `do`, in milliseconds.
    pub fn entry_within(&mut self, entry: EntryId, ms: i64) -> &mut Builder {
        if let Some(row) = self.t.entries.get_mut(entry.index()) {
            row.within = Some(ms);
        }
        self
    }

    /// The action an entry runs instead once its `do`'s deadline has come.
    pub fn entry_else(&mut self, entry: EntryId, action: ActionId) -> &mut Builder {
        if let Some(row) = self.t.entries.get_mut(entry.index()) {
            row.else_ = Some(action);
        }
        self
    }

    /// Emit a body into the code pool exactly as written, with no `return`
    /// added.
    pub fn body(&mut self, write: impl FnOnce(&mut Emitter)) -> Code {
        let mut emitter = Emitter {
            builder: self,
            code: Vec::new(),
            locals: 0,
            labels: Vec::new(),
            patches: Vec::new(),
        };
        write(&mut emitter);
        let (code, locals) = emitter.finish();
        let start = number_of(self.t.code.len());
        let len = number_of(code.len());
        self.t.code.extend(code);
        Code { start, len, locals }
    }

    /// The tables. The router's row names the location type, if
    /// [`Builder::location_type`] made one. As the compiler marks them, an
    /// action that stores a router it was handed in the router's slot needs
    /// a client, and an action that sends into a
    /// mutation whose `then` needs a client needs one too (its answer comes
    /// back where the send was made), unless its home was marked by hand;
    /// `then` actions may come later, so this goes round until nothing
    /// changes.
    pub fn finish(mut self) -> Tables {
        if let Some(router) = self.t.router.as_mut() {
            router.location = self.location_type;
        }
        self.lay_out();
        // In the loader's order, each row once.
        self.t.object_arms.sort_by_key(|one| (one.component, one.object, one.arm));
        self.t.object_arms.dedup();
        // An action that stores a router it was handed in the router's
        // slot can grow the stack, as a `push` can.
        for i in 0..self.t.actions.len() {
            let action = ActionId(number_of(i));
            let handed = !self.homed.contains(&action)
                && self
                    .t
                    .actions
                    .get(i)
                    .and_then(|row| self.t.body(row.body))
                    .is_some_and(|body| crate::load_router::stores_handed(&self.t, action, body).is_some());
            if let Some(row) = self.t.actions.get_mut(i).filter(|_| handed) {
                row.home = Home::Client;
            }
        }
        for _ in 0..self.t.actions.len() {
            let t = &self.t;
            let then_client = |row: &ActionRow| {
                t.body(row.body).unwrap_or(&[]).iter().any(|instr| match instr {
                    Instr::SendInto { mutation, .. } => t.mutation(*mutation).is_some_and(|m| {
                        m.then
                            .and_then(|action| t.actions.get(action.index()))
                            .is_some_and(ActionRow::needs_client)
                            || m.else_action
                                .and_then(|action| t.actions.get(action.index()))
                                .is_some_and(ActionRow::needs_client)
                    }),
                    _ => false,
                })
            };
            let next = (0..t.actions.len()).find(|&i| {
                !self.homed.contains(&ActionId(number_of(i)))
                    && t.actions.get(i).is_some_and(|row| !row.needs_client() && then_client(row))
            });
            match next.and_then(|i| self.t.actions.get_mut(i)) {
                Some(row) => row.home = Home::Client,
                None => break,
            }
        }
        self.t
    }
}

impl Builder {
    /// Each component's props, own slots, own actions and bindings next to
    /// each other in component order, and each route's prop rows, one per
    /// prop of its component: the fill given, or for a prop
    /// [`Builder::handler`] made its action. A prop left unfilled gets a
    /// body outside the code pool, which the loader refuses.
    fn lay_out(&mut self) {
        let parts = core::mem::take(&mut self.parts);
        for (c, part) in parts.iter().enumerate() {
            let props: Rows<PropId> = Rows::new(number_of(self.t.props.len()), number_of(part.props.len()));
            let slots: Rows<OwnSlotId> =
                Rows::new(number_of(self.t.component_slots.len()), number_of(part.slots.len()));
            let actions: Rows<ComponentActionId> =
                Rows::new(number_of(self.t.component_actions.len()), number_of(part.actions.len()));
            let bindings: Rows<BindingId> = Rows::new(number_of(self.t.bindings.len()), number_of(part.bindings.len()));
            let inputs: Rows<InputId> = Rows::new(number_of(self.t.inputs.len()), number_of(part.inputs.len()));
            self.t.inputs.extend(part.inputs.iter().cloned());
            self.t.props.extend(part.props.iter().cloned());
            self.t.component_slots.extend(part.slots.iter().cloned());
            self.t.component_actions.extend(part.actions.iter().cloned());
            // In order of binding, each binding's in the order given.
            let mut targets = part.targets.clone();
            targets.sort_by_key(|(binding, _)| *binding);
            self.t.binding_targets.extend(targets.iter().map(|(binding, target)| BindingTargetRow {
                binding: BindingId(bindings.start.saturating_add(*binding)),
                element: target.element,
                position: target.position,
                property: target.property,
                kind: target.kind,
            }));
            let mut site_targets = part.site_targets.clone();
            site_targets.sort_by_key(|(binding, _)| *binding);
            self.t.site_targets.extend(site_targets.iter().map(|(binding, target)| SiteTargetRow {
                binding: BindingId(bindings.start.saturating_add(*binding)),
                arm: target.arm,
                root: target.root,
                position: target.position,
                property: target.property,
                kind: target.kind,
            }));
            self.t.bindings.extend(part.bindings.iter().cloned());
            for (local_binding, row) in &part.shared_elements {
                let mut resolved = row.clone();
                if let Some(local) = local_binding {
                    resolved.key = crate::scene::SharedElementKey::Binding(BindingId(bindings.start.saturating_add(*local)));
                }
                self.t.shared_elements.push(resolved);
            }
            if let Some(row) = self.t.components.get_mut(c) {
                row.props = props;
                row.slots = slots;
                row.actions = actions;
                row.bindings = bindings;
                row.inputs = inputs;
                row.objects = number_of(part.objects.len());
            }
        }
        // Finalize command-route `motion_inputs` from per-component local input
        // offsets into global `InputId`s now that `components[c].inputs` is set.
        for motion in &self.t.motions {
            let Some(base) = self.t.components.get(motion.component.index()).map(|c| c.inputs.start) else {
                continue;
            };
            let Some(end) = motion.inputs.end() else { continue };
            if let Some(slice) = self.t.motion_inputs.get_mut(motion.inputs.start as usize..end as usize) {
                for row in slice {
                    if row.input.0 != u32::MAX {
                        row.input = InputId(base.saturating_add(row.input.0));
                    }
                }
            }
        }
        // Pack use-site constants in arm order so `ArmRow::site` tiles `site_constants`.
        let site_constants = core::mem::take(&mut self.site_constants);
        if !site_constants.is_empty() {
            let mut by_arm: HashMap<ArmId, Vec<SiteConstantRow>> = HashMap::new();
            for (for_arm, row) in site_constants {
                by_arm.entry(for_arm).or_default().push(row);
            }
            for (i, arm) in self.t.arms.iter_mut().enumerate() {
                let id = ArmId(number_of(i));
                let start = number_of(self.t.site_constants.len());
                if let Some(rows) = by_arm.remove(&id) {
                    self.t.site_constants.extend(rows);
                }
                let len = number_of(self.t.site_constants.len()).saturating_sub(start);
                arm.site = if len == 0 { Rows::empty() } else { Rows::new(start, len) };
            }
        }
        // Pack exit animations in element order so `exit_animations` is
        // strictly ascending by element and its ranges tile `exit_objects`,
        // `exit_constants`, and `exit_targets`.
        let mut exits = core::mem::take(&mut self.exit_animations);
        exits.sort_by_key(|exit| exit.element);
        for exit in exits {
            let obj_start = number_of(self.t.exit_objects.len());
            for obj in exit.objects {
                let const_start = number_of(self.t.exit_constants.len());
                for (property, value) in obj.constants {
                    self.t.exit_constants.push(ConstantRow { property, value });
                }
                let const_len = number_of(self.t.exit_constants.len()).saturating_sub(const_start);
                self.t.exit_objects.push(ExitObjectRow {
                    kind: obj.kind,
                    constants: Rows::<ExitConstantId>::new(const_start, const_len),
                });
            }
            let obj_len = number_of(self.t.exit_objects.len()).saturating_sub(obj_start);
            let target_start = number_of(self.t.exit_targets.len());
            self.t.exit_targets.extend(exit.targets);
            let target_len = number_of(self.t.exit_targets.len()).saturating_sub(target_start);
            self.t.exit_animations.push(ExitAnimationRow {
                element: exit.element,
                definition: exit.definition,
                objects: Rows::<ExitObjectId>::new(obj_start, obj_len),
                targets: Rows::<ExitTargetId>::new(target_start, target_len),
            });
        }
        let fills = core::mem::take(&mut self.fills);
        // Forward insertion preserves last-fill-wins semantics identically to `iter().rev().find(...)`.
        let mut fill_index: HashMap<(RouteId, u16), Fill> = HashMap::with_capacity(fills.len());
        for (route, prop, fill) in fills {
            fill_index.insert((route, prop), fill);
        }
        for r in 0..self.t.routes.len() {
            let route = RouteId(number_of(r));
            let Some(component) = self.t.routes.get(r).map(|row| row.component) else {
                continue;
            };
            let part = parts.get(component.index());
            let count = part.map_or(0, |part| part.props.len());
            let start = number_of(self.t.route_props.len());
            for p in 0..count {
                let position = u16::try_from(p).unwrap_or(u16::MAX);
                let given = fill_index.get(&(route, position)).copied();
                let made = part.and_then(|part| part.filled.iter().find(|(prop, _)| *prop == position));
                let fill = match (given, made) {
                    (Some(fill), _) => fill,
                    (None, Some((_, action))) => Fill::Action {
                        action: *action,
                        leading: Rows::empty(),
                    },
                    (None, None) => Fill::Value(Code {
                        start: u32::MAX,
                        len: 0,
                        locals: 0,
                    }),
                };
                self.t.route_props.push(RoutePropRow { route, fill });
            }
            if let Some(row) = self.t.routes.get_mut(r) {
                row.props = Rows::<RoutePropId>::new(start, number_of(count));
            }
        }
        let stack_fills = core::mem::take(&mut self.stack_fills);
        // Forward insertion preserves last-fill-wins semantics identically to `iter().rev().find(...)`.
        let mut stack_fill_index: HashMap<(StackRouteId, u16), Fill> =
            HashMap::with_capacity(stack_fills.len());
        for (route, prop, fill) in stack_fills {
            stack_fill_index.insert((route, prop), fill);
        }
        let stack_parts = core::mem::take(&mut self.stack_parts);
        for (r, (names, detents)) in stack_parts.iter().enumerate() {
            let route = StackRouteId(number_of(r));
            let params: Rows<crate::ids::PathParamId> =
                Rows::new(number_of(self.t.path_params.len()), number_of(names.len()));
            for name in names {
                let name = self.string(name);
                self.t.path_params.push(PathParamRow { route, name });
            }
            let held: Rows<crate::ids::DetentId> = Rows::new(number_of(self.t.detents.len()), number_of(detents.len()));
            for detent in detents {
                self.t.detents.push(DetentRow { route, detent: *detent });
            }
            let Some(component) = self.t.stack_routes.get(r).map(|row| row.component) else {
                continue;
            };
            let part = parts.get(component.index());
            let count = part.map_or(0, |part| part.props.len());
            let start = number_of(self.t.stack_props.len());
            for p in 0..count {
                let position = u16::try_from(p).unwrap_or(u16::MAX);
                let given = stack_fill_index.get(&(route, position)).copied();
                let made = part.and_then(|part| part.filled.iter().find(|(prop, _)| *prop == position));
                let fill = match (given, made) {
                    (Some(fill), _) => fill,
                    (None, Some((_, action))) => Fill::Action {
                        action: *action,
                        leading: Rows::empty(),
                    },
                    (None, None) => Fill::Value(Code {
                        start: u32::MAX,
                        len: 0,
                        locals: 0,
                    }),
                };
                self.t.stack_props.push(StackPropRow { route, fill });
            }
            if let Some(row) = self.t.stack_routes.get_mut(r) {
                row.params = params;
                row.detents = held;
                row.props = Rows::<StackPropId>::new(start, number_of(count));
            }
        }
        // A swipe's control whose `disabled=` is a binding reads the one of
        // its object under the key the machine writes it to; none found is
        // a binding past the table, which the loader refuses.
        let disabled_key = self.t.strings.iter().position(|s| s == DISABLED_KEY);
        for control in core::mem::take(&mut self.bound_presses) {
            let Some(row) = self.t.swipe_controls.get(control.index()).copied() else {
                continue;
            };
            let range = self.t.components.get(row.component.index()).map_or(Rows::empty(), |c| c.bindings);
            let found = range.iter().find(|binding: &BindingId| {
                self.t.bindings.get(binding.index()).is_some_and(|b| b.object == row.object && Some(b.key.index()) == disabled_key)
            });
            if let (Some(binding), Some(row)) = (found, self.t.swipe_controls.get_mut(control.index())) {
                row.disabled = SwipeDisabled::Bound(binding);
            }
        }
        self.parts = parts;
    }
}

/// A task's schedule, as [`Builder::task`] takes it: a length in
/// milliseconds, an expression giving an `option<moment>`, or `change`.
pub enum TaskSchedule<'a> {
    After(i64),
    AfterMoment(&'a dyn Fn(&mut Emitter)),
    Every(i64),
    Change,
}

/// A jump target, placed with [`Emitter::place`].
#[derive(Clone, Copy, Debug)]
pub struct Label(usize);

/// Writes one body's instructions.
pub struct Emitter<'b> {
    builder: &'b mut Builder,
    code: Vec<Instr>,
    locals: u16,
    labels: Vec<Option<u32>>,
    patches: Vec<(usize, Label)>,
}

impl Emitter<'_> {
    fn finish(mut self) -> (Vec<Instr>, u16) {
        for (at, label) in core::mem::take(&mut self.patches) {
            // A label never placed jumps nowhere, which the loader refuses.
            let target = self.labels.get(label.0).copied().flatten().unwrap_or(u32::MAX);
            if let Some(instr) = self.code.get_mut(at) {
                *instr = match *instr {
                    Instr::Jump(_) => Instr::Jump(target),
                    Instr::JumpIfFalse(_) => Instr::JumpIfFalse(target),
                    Instr::JumpIfNone(_) => Instr::JumpIfNone(target),
                    other => other,
                };
            }
        }
        (self.code, self.locals)
    }

    /// Emit any instruction as it is.
    pub fn raw(&mut self, instr: Instr) -> &mut Self {
        self.code.push(instr);
        self
    }

    /// The offset the next instruction will have.
    pub fn here(&self) -> u32 {
        number_of(self.code.len())
    }

    /// A new local of this body.
    pub fn local(&mut self) -> u16 {
        let local = self.locals;
        self.locals = self.locals.saturating_add(1);
        local
    }

    pub fn string(&mut self, s: &str) -> StrId {
        self.builder.string(s)
    }

    pub fn number(&mut self, n: f64) -> &mut Self {
        self.raw(Instr::Number(n))
    }

    pub fn boolean(&mut self, b: bool) -> &mut Self {
        self.raw(Instr::Bool(b))
    }

    pub fn text(&mut self, s: &str) -> &mut Self {
        let id = self.builder.string(s);
        self.raw(Instr::Text(id))
    }

    pub fn none(&mut self) -> &mut Self {
        self.raw(Instr::None)
    }

    pub fn duration(&mut self, ms: i64) -> &mut Self {
        self.raw(Instr::Duration(ms))
    }

    pub fn moment(&mut self, ms: i64) -> &mut Self {
        self.raw(Instr::Moment(ms))
    }

    pub fn constant(&mut self, value: Value) -> &mut Self {
        let id = self.builder.constant(value);
        self.raw(Instr::Const(id))
    }

    pub fn some(&mut self) -> &mut Self {
        self.raw(Instr::Some)
    }

    pub fn record(&mut self, count: u16) -> &mut Self {
        self.raw(Instr::Record(count))
    }

    pub fn list(&mut self, count: u16) -> &mut Self {
        self.raw(Instr::List(count))
    }

    pub fn slot(&mut self, slot: SlotId) -> &mut Self {
        self.raw(Instr::Slot(slot))
    }

    pub fn derive(&mut self, derive: DeriveId) -> &mut Self {
        self.raw(Instr::Derive(derive))
    }

    pub fn param(&mut self, index: u16) -> &mut Self {
        self.raw(Instr::Param(index))
    }

    pub fn get_local(&mut self, local: u16) -> &mut Self {
        self.raw(Instr::Local(local))
    }

    pub fn set_local(&mut self, local: u16) -> &mut Self {
        self.raw(Instr::SetLocal(local))
    }

    pub fn field(&mut self, index: u16) -> &mut Self {
        self.raw(Instr::Field(index))
    }

    pub fn item(&mut self) -> &mut Self {
        self.raw(Instr::Item)
    }

    /// `valid(value)`: whether a record of `shape` passes its rules.
    pub fn valid(&mut self, shape: TypeId) -> &mut Self {
        self.raw(Instr::Valid(shape))
    }

    /// `problem(value.field)`: the word of the first rule of `field` its
    /// value breaks, or `none`.
    pub fn problem(&mut self, field: FieldId) -> &mut Self {
        self.raw(Instr::Problem(field))
    }

    pub fn add(&mut self) -> &mut Self {
        self.raw(Instr::Add)
    }

    pub fn subtract(&mut self) -> &mut Self {
        self.raw(Instr::Subtract)
    }

    pub fn multiply(&mut self) -> &mut Self {
        self.raw(Instr::Multiply)
    }

    pub fn divide(&mut self) -> &mut Self {
        self.raw(Instr::Divide)
    }

    pub fn remainder(&mut self) -> &mut Self {
        self.raw(Instr::Remainder)
    }

    pub fn negate(&mut self) -> &mut Self {
        self.raw(Instr::Negate)
    }

    pub fn equal(&mut self) -> &mut Self {
        self.raw(Instr::Equal)
    }

    pub fn not_equal(&mut self) -> &mut Self {
        self.raw(Instr::NotEqual)
    }

    pub fn less(&mut self) -> &mut Self {
        self.raw(Instr::Less)
    }

    pub fn less_or_equal(&mut self) -> &mut Self {
        self.raw(Instr::LessOrEqual)
    }

    pub fn greater(&mut self) -> &mut Self {
        self.raw(Instr::Greater)
    }

    pub fn greater_or_equal(&mut self) -> &mut Self {
        self.raw(Instr::GreaterOrEqual)
    }

    pub fn not(&mut self) -> &mut Self {
        self.raw(Instr::Not)
    }

    pub fn concat(&mut self) -> &mut Self {
        self.raw(Instr::Concat)
    }

    pub fn unwrap(&mut self) -> &mut Self {
        self.raw(Instr::Unwrap)
    }

    pub fn call(&mut self, builtin: Builtin) -> &mut Self {
        self.raw(Instr::Call(builtin.number()))
    }

    pub fn store(&mut self, slot: SlotId) -> &mut Self {
        self.raw(Instr::StoreSlot(slot))
    }

    /// Read one of the component's own slots, by position.
    pub fn own(&mut self, position: u16) -> &mut Self {
        self.raw(Instr::Own(position))
    }

    /// Read one of the component's value props, by position.
    pub fn prop(&mut self, position: u16) -> &mut Self {
        self.raw(Instr::Prop(position))
    }

    /// Store one of the component's own slots, by position.
    pub fn store_own(&mut self, position: u16) -> &mut Self {
        self.raw(Instr::StoreOwn(position))
    }

    /// Call one of the component's action props with the top `args` values
    /// as its arguments.
    pub fn call_prop(&mut self, position: u16, args: u16) -> &mut Self {
        self.record(args).raw(Instr::CallProp(position))
    }

    /// Fire the trigger `trigger` on an object of the component.
    pub fn fire(&mut self, object: ObjectId, trigger: &str) -> &mut Self {
        let trigger = self.string(trigger);
        self.raw(Instr::Fire { object, trigger })
    }

    /// Trigger an imperative client haptic preset (with optional intensity on stack).
    pub fn haptic(&mut self, has_intensity: bool) -> &mut Self {
        self.raw(Instr::Haptic { has_intensity })
    }

    pub fn ret(&mut self) -> &mut Self {
        self.raw(Instr::Return)
    }

    /// `go(route)`, or with `replace`, `go(route, replace)`.
    pub fn go(&mut self, route: RouteId, replace: bool) -> &mut Self {
        self.raw(Instr::Go { route, replace })
    }

    pub fn back(&mut self) -> &mut Self {
        self.raw(Instr::Back)
    }

    /// `dismiss`, with the reason the optional text on the stack.
    pub fn dismiss(&mut self) -> &mut Self {
        self.raw(Instr::Dismiss)
    }

    /// `dismiss("reason")`, or `dismiss` with no reason.
    pub fn dismiss_with(&mut self, reason: Option<&str>) -> &mut Self {
        match reason {
            Some(reason) => self.text(reason).some(),
            None => self.none(),
        };
        self.dismiss()
    }

    pub fn exit(&mut self) -> &mut Self {
        self.raw(Instr::Exit)
    }

    /// The router's value: its slot, read.
    pub fn router_value(&mut self, slot: SlotId) -> &mut Self {
        self.raw(Instr::Slot(slot))
    }

    /// `path(route, ...)` of the top `count` texts, the parameter values in
    /// path order.
    pub fn path(&mut self, route: StackRouteId, count: u16) -> &mut Self {
        self.raw(Instr::Router(RouterOp::Path { route, count }))
    }

    /// `push(router, place)`, the place on top of the router.
    pub fn router_push(&mut self) -> &mut Self {
        self.raw(Instr::Router(RouterOp::Push))
    }

    /// `back(router)`.
    pub fn router_back(&mut self) -> &mut Self {
        self.raw(Instr::Router(RouterOp::Back))
    }

    /// `empty(router)`.
    pub fn router_empty(&mut self) -> &mut Self {
        self.raw(Instr::Router(RouterOp::Empty))
    }

    /// `replace(router, place)`, the place on top of the router.
    pub fn router_replace(&mut self) -> &mut Self {
        self.raw(Instr::Router(RouterOp::Replace))
    }

    /// `go(router, place)`, the place on top of the router.
    pub fn router_go(&mut self) -> &mut Self {
        self.raw(Instr::Router(RouterOp::Go))
    }

    /// `open(router, place)`, the place on top of the router.
    pub fn router_open(&mut self) -> &mut Self {
        self.raw(Instr::Router(RouterOp::Open))
    }

    /// `top(router)`: the top entry, as an optional.
    pub fn router_top(&mut self) -> &mut Self {
        self.raw(Instr::Router(RouterOp::Top))
    }

    /// `depth(router)`.
    pub fn router_depth(&mut self) -> &mut Self {
        self.raw(Instr::Router(RouterOp::Depth))
    }

    /// The entry's id.
    pub fn entry_id(&mut self) -> &mut Self {
        self.raw(Instr::Router(RouterOp::EntryId))
    }

    /// The entry's route's name.
    pub fn entry_route(&mut self) -> &mut Self {
        self.raw(Instr::Router(RouterOp::EntryRoute))
    }

    /// The entry's parameter value at `position`.
    pub fn entry_param(&mut self, position: u16) -> &mut Self {
        self.raw(Instr::Router(RouterOp::EntryParam(position)))
    }

    /// Whether the entry's presentation has settled (`e.presented`).
    pub fn entry_presented(&mut self) -> &mut Self {
        self.raw(Instr::Router(RouterOp::EntryPresented))
    }

    /// `query(entry, name)`: the first value of `name` in the entry's
    /// query, decoded.
    pub fn router_query(&mut self, name: &str) -> &mut Self {
        let name = self.string(name);
        self.raw(Instr::Router(RouterOp::Query(name)))
    }

    /// In an action of a plan with a router: store `change` of the router,
    /// with `place` making the place first when the change takes one. For
    /// a step's tests: `slot r; <place>; push; store_slot r`.
    pub fn change_router(&mut self, slot: SlotId, op: RouterOp, place: impl FnOnce(&mut Self)) -> &mut Self {
        self.raw(Instr::Slot(slot));
        if matches!(op, RouterOp::Push | RouterOp::Replace | RouterOp::Go | RouterOp::Open) {
            place(self);
        }
        self.raw(Instr::Router(op));
        self.raw(Instr::StoreSlot(slot))
    }

    /// End the record with the record on the stack as its answer, a value
    /// of the entry's answer type.
    pub fn answer(&mut self) -> &mut Self {
        self.raw(Instr::Answer)
    }

    /// Tell `ext`, a declaration with no answer type, with the top `args`
    /// values as its arguments.
    pub fn send(&mut self, ext: ExternId, args: u16) -> &mut Self {
        self.record(args).raw(Instr::Send(ext))
    }

    /// Send the top `args` values as arguments to `ext`, its answer landing
    /// in `mutation`.
    pub fn send_into(&mut self, ext: ExternId, mutation: MutationId, args: u16) -> &mut Self {
        self.record(args).raw(Instr::SendInto { ext, mutation })
    }

    /// Assign `none` to `mutation`.
    pub fn clear_mutation(&mut self, mutation: MutationId) -> &mut Self {
        self.raw(Instr::ClearMutation(mutation))
    }

    /// The mutation's value, `none` before an answer.
    pub fn mutation_value(&mut self, mutation: MutationId) -> &mut Self {
        self.raw(Instr::Mutation(mutation))
    }

    /// Ask `read` again.
    pub fn refresh(&mut self, read: ReadId) -> &mut Self {
        self.raw(Instr::Refresh(read))
    }

    /// The read's latest answer, `none` before one.
    pub fn read_value(&mut self, read: ReadId) -> &mut Self {
        self.raw(Instr::ReadValue(read))
    }

    /// `pending(read)`.
    pub fn read_pending(&mut self, read: ReadId) -> &mut Self {
        self.raw(Instr::ReadPending(read))
    }

    /// `failed(read)`.
    pub fn read_failed(&mut self, read: ReadId) -> &mut Self {
        self.raw(Instr::ReadFailed(read))
    }

    /// `failure(read)`, as an optional of `ty`, the `Failure` shape.
    pub fn read_failure(&mut self, read: ReadId, ty: TypeId) -> &mut Self {
        self.raw(Instr::ReadFailure { read, ty })
    }

    /// `current(read)`.
    pub fn read_current(&mut self, read: ReadId) -> &mut Self {
        self.raw(Instr::ReadCurrent(read))
    }

    /// `pending(mutation)`.
    pub fn mutation_pending(&mut self, mutation: MutationId) -> &mut Self {
        self.raw(Instr::MutationPending(mutation))
    }

    /// `failed(mutation)`.
    pub fn mutation_failed(&mut self, mutation: MutationId) -> &mut Self {
        self.raw(Instr::MutationFailed(mutation))
    }

    /// `failure(mutation)`, as an optional of `ty`, the `Failure` shape.
    pub fn mutation_failure(&mut self, mutation: MutationId, ty: TypeId) -> &mut Self {
        self.raw(Instr::MutationFailure { mutation, ty })
    }

    pub fn now(&mut self) -> &mut Self {
        self.raw(Instr::Now)
    }

    pub fn app_open(&mut self) -> &mut Self {
        self.raw(Instr::AppOpen)
    }

    pub fn here_fact(&mut self) -> &mut Self {
        self.app_open()
    }

    pub fn clear_fact(&mut self) -> &mut Self {
        self.raw(Instr::Clear)
    }

    /// A resource's value, as an optional.
    pub fn resource(&mut self, resource: ResourceId) -> &mut Self {
        self.raw(Instr::Resource(resource))
    }

    /// A resource's state, as a value of `ty`, an enum of three.
    pub fn resource_state(&mut self, resource: ResourceId, ty: TypeId) -> &mut Self {
        self.raw(Instr::ResourceState { resource, ty })
    }

    /// A host fact's value.
    pub fn fact(&mut self, fact: FactId) -> &mut Self {
        self.raw(Instr::Fact(fact))
    }

    /// `since` of the moment on the stack.
    pub fn since(&mut self) -> &mut Self {
        self.raw(Instr::Since)
    }

    /// `since` of a fact: how long ago it last became true, as an
    /// `option<duration>`.
    pub fn since_fact(&mut self, of: FactRef) -> &mut Self {
        self.raw(Instr::SinceFact(of))
    }

    /// One field of the environment. Only a binding reads one.
    pub fn env(&mut self, field: EnvField) -> &mut Self {
        self.raw(Instr::Env(field))
    }

    /// A label to place later.
    pub fn label(&mut self) -> Label {
        self.labels.push(None);
        Label(self.labels.len().saturating_sub(1))
    }

    /// Place a label at the next instruction.
    pub fn place(&mut self, label: Label) -> &mut Self {
        let here = self.here();
        if let Some(slot) = self.labels.get_mut(label.0) {
            *slot = Some(here);
        }
        self
    }

    fn jump_to(&mut self, instr: Instr, label: Label) -> &mut Self {
        let at = self.code.len();
        self.patches.push((at, label));
        self.raw(instr)
    }

    pub fn jump(&mut self, label: Label) -> &mut Self {
        self.jump_to(Instr::Jump(0), label)
    }

    pub fn jump_if_false(&mut self, label: Label) -> &mut Self {
        self.jump_to(Instr::JumpIfFalse(0), label)
    }

    pub fn jump_if_none(&mut self, label: Label) -> &mut Self {
        self.jump_to(Instr::JumpIfNone(0), label)
    }

    /// `cond ? a : b` as a value.
    pub fn if_else(
        &mut self,
        cond: impl FnOnce(&mut Self),
        then: impl FnOnce(&mut Self),
        otherwise: impl FnOnce(&mut Self),
    ) -> &mut Self {
        let other = self.label();
        let end = self.label();
        cond(self);
        self.jump_if_false(other);
        then(self);
        self.jump(end);
        self.place(other);
        otherwise(self);
        self.place(end)
    }

    /// `a and b`, short-circuiting.
    pub fn and(&mut self, a: impl FnOnce(&mut Self), b: impl FnOnce(&mut Self)) -> &mut Self {
        self.if_else(a, b, |e| {
            e.boolean(false);
        })
    }

    /// `a or b`, short-circuiting.
    pub fn or(&mut self, a: impl FnOnce(&mut Self), b: impl FnOnce(&mut Self)) -> &mut Self {
        self.if_else(
            a,
            |e| {
                e.boolean(true);
            },
            b,
        )
    }

    /// `match a { case some(v) => v, case none => b }`: what the option
    /// `a` holds, or `b` when it is `none`.
    pub fn or_else(&mut self, a: impl FnOnce(&mut Self), b: impl FnOnce(&mut Self)) -> &mut Self {
        let missing = self.label();
        let end = self.label();
        a(self);
        self.jump_if_none(missing);
        self.jump(end);
        self.place(missing);
        b(self);
        self.place(end)
    }

    fn region(&mut self, filter: bool, item: u16, body: impl FnOnce(&mut Self)) -> &mut Self {
        let at = self.code.len();
        self.raw(if filter {
            Instr::Filter { item, len: 0 }
        } else {
            Instr::Map { item, len: 0 }
        });
        body(self);
        self.raw(Instr::EndRegion);
        let len = number_of(self.code.len().saturating_sub(at).saturating_sub(1));
        if let Some(instr) = self.code.get_mut(at) {
            *instr = if filter {
                Instr::Filter { item, len }
            } else {
                Instr::Map { item, len }
            };
        }
        self
    }

    /// Map the list on the stack: `body` computes each item's new value, with
    /// the item in local `item`.
    pub fn map(&mut self, item: u16, body: impl FnOnce(&mut Self)) -> &mut Self {
        self.region(false, item, body)
    }

    /// Filter the list on the stack: `body` computes whether to keep the item
    /// in local `item`.
    pub fn filter(&mut self, item: u16, body: impl FnOnce(&mut Self)) -> &mut Self {
        self.region(true, item, body)
    }
}
