//! Loading is checking. [`Plan::load`] takes a draft and either refuses it,
//! naming the table, row and field, or returns a [`Plan`] whose every index,
//! range and code body has been checked. It is the only way to get a plan.

use core::fmt;

use crate::dump::{PlanName, dump, metered_name};
use crate::flow::{ArmPropFill, EngineValue, Fill, PropType, RegionKind, Shows};
use crate::ids::{
    ActionId, ArmId, ArmPropId, BindingId, ComponentActionId, ComponentId, DeriveId, EngineEventId, EntryId, EnumValueId, ExitAnimationId, ExternId, FactId,
    ElementId, HandlerId, InputId, MotionId, MutationId, ObjectId, ReadId, RegionId, ResourceId, RouteId, RoutePropId, RowId, SlotId,
    StackPropId, StrId, TypeId, VariantFieldId, VariantId,
};
use crate::load_externs::{check_extern_rows, check_needed_externs};
use crate::load_flow::check_flow;
use crate::load_known::check_known_rows;
use crate::load_router::{
    Holds, RouterCode, Tag, check_router_code, check_router_handing, check_router_rows, kept_slots, router_holds, stores_handed, tag_of,
};
use crate::load_rules::{Judged, check_rule_rows};
use crate::load_time::check_time;
use crate::load_element::{Content, Made, SiteObjects, SiteOverrides, check_elements, check_exit_animations, check_follows, check_made_seats, check_motions, check_site, content};
use crate::load_view::{ArmAt, Under, object_arms};
use crate::instr::{Builtin, Code, EnvField, Instr, RouterOp};
use crate::known::{FactRef, Schedule};
use crate::limits::{LOAD_WORK_PER_UNIT, MAX_LOCALS, MAX_NESTING, MAX_STACK, MAX_VALUE_DEPTH, PlanLimits};
use crate::tables::{ActionRow, FieldRow, Place, PlanKind, Tables, TypeKind, search_steps};
use crate::value::Measure;

/// The machine level this build of the machine runs. The machine only grows:
/// a later level runs every plan an earlier one ran.
pub const MACHINE_LEVEL: u32 = 1;

/// What a host provides beyond the machine level: its named features, the
/// externs it can perform, by name and place, and whether it is the server.
/// Whether a host checks the externs of one side or both is its own
/// business: this is what it has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Provides {
    pub(crate) features: Vec<String>,
    pub(crate) externs: Vec<(String, Place)>,
    /// Whether the host loading is the server. Only the server loads a
    /// server program: what a client must not see is never sent to one.
    pub(crate) server: bool,
}

impl Provides {
    pub fn new<S: Into<String>>(features: impl IntoIterator<Item = S>) -> Provides {
        Provides {
            features: features.into_iter().map(Into::into).collect(),
            externs: Vec::new(),
            server: false,
        }
    }

    /// No named features and no externs.
    pub fn nothing() -> Provides {
        Provides::default()
    }

    /// The same, also performing these externs.
    pub fn performing<S: Into<String>>(mut self, externs: impl IntoIterator<Item = (S, Place)>) -> Provides {
        self.externs.extend(externs.into_iter().map(|(name, place)| (name.into(), place)));
        self
    }

    /// The same, said by the server.
    pub fn on_server(mut self) -> Provides {
        self.server = true;
        self
    }

    /// Whether this is the server.
    pub fn is_server(&self) -> bool {
        self.server
    }

    pub fn has(&self, feature: &str) -> bool {
        self.features.iter().any(|provided| provided == feature)
    }

    /// Whether this host performs the extern `name` where it runs.
    pub fn performs(&self, name: &str, place: Place) -> bool {
        self.externs.iter().any(|(provided, at)| provided == name && *at == place)
    }
}

/// How a synthetic slot carrier component forwards its own inherited color and
/// color-scheme props to a mounted `Filled::Slot` child.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotCarrierKind {
    /// Ordinary component or locally color-scoped fill (`$slot_scoped_*`):
    /// never overrides a child slot fill's emitted inherited props.
    None,
    /// Full placement/forwarding carrier (`$slot_ctx_*`, `$slot_fwd_*`, or
    /// pass-through `$slot_*` with `RegionKind::Children`): forwards inherited
    /// color, dark-color, and scheme.
    All,
    /// Scheme-only forwarding fill with fixed dark scheme
    /// (`$slot_scheme_dark_*` with `RegionKind::Children`): forwards outer
    /// inherited color/dark-color and supplies `inherited dark = Some(true)`.
    ColorAndDark,
    /// Scheme-only forwarding fill with fixed light scheme
    /// (`$slot_scheme_light_*` with `RegionKind::Children`): forwards outer
    /// inherited color/dark-color and supplies `inherited dark = Some(false)`.
    ColorAndLight,
    /// Legacy format-26 scheme-only forwarding fill (`$slot_scheme_<n>` with
    /// `RegionKind::Children`): forwards outer inherited color/dark-color only
    /// while preserving the child slot fill's own emitted `inherited dark`.
    ColorOnly,
}

/// A plan that loaded: checked, immutable, named.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    tables: Tables,
    name: PlanName,
    /// What the bodies hold, worked out once while they are checked; not
    /// columns of the plan.
    marks: Marks,
    /// The arm each binding, input and region sits beneath, from
    /// `object_arms`, worked out once while it is checked.
    under: Under,
    /// Which element makes each object the plan names, worked out once
    /// while the elements are checked.
    made: Made,
    /// Each created arm's content, worked out once after the elements are
    /// checked.
    content: Content,
    /// Properties given at placed use sites across `site_constants` and
    /// `site_targets`, sorted and distinct.
    site_overrides: SiteOverrides,
    /// Per component: `(region_id, child_component)` when the component is a
    /// rootless single-use wrapper (0 root elements and a single placed
    /// `RegionKind::Use` on `ObjectId(0)` showing a component).
    single_use_wrappers: Vec<Option<(RegionId, ComponentId)>>,
    /// Per element: its exit animation row, when it has one.
    element_exits: Vec<Option<ExitAnimationId>>,
    /// Per `InputId`: the command-route `(MotionId, input_part_pos)` wired to
    /// that input, when it drives a command-route animator instead of a file
    /// state machine.
    motion_inputs: Vec<Option<(MotionId, u32)>>,
    /// Per component: how it forwards inherited color/scheme into a mounted
    /// `Filled::Slot` child, precomputed once during metered load for O(1)
    /// lookup during view steps.
    slot_placement_carriers: Vec<SlotCarrierKind>,
    /// The structural [`PlanLimits`] this plan was validated and loaded under.
    limits: PlanLimits,
}

/// What checking the bodies marks, across every body: what a saved record
/// is checked against, so it names only what some step could have made.
#[derive(Clone, Debug, Default, PartialEq)]
struct Marks {
    /// Per action: whether its body presents (holds a `go`, or in a plan
    /// with a router a `push`, `replace` or `go` of the router).
    presents: Vec<bool>,
    /// Per route: whether some `go` presents it.
    routes: Vec<bool>,
    /// Per declaration: whether some told send (`Instr::Send`) names it.
    sends: Vec<bool>,
    /// Each extern some `send into` sends into each mutation, sorted and
    /// distinct.
    sent_into: Vec<(ExternId, MutationId)>,
    /// What each derive, each value prop a route fills and each binding
    /// reads, sorted and distinct: worked out from the bodies, so the step
    /// can tell what changed without running code. Empty for an action
    /// fill.
    derive_reads: Vec<Vec<Read>>,
    prop_reads: Vec<Vec<Read>>,
    /// The same for each value a row of the router's stack gives a prop;
    /// the entry it is worked out for is not a read.
    stack_prop_reads: Vec<Vec<Read>>,
    binding_reads: Vec<Vec<Read>>,
    /// The same for each read's `when` and arguments together.
    ask_reads: Vec<Vec<Read>>,
    /// The same for each region's subject, each value an arm gives a prop
    /// (the item and index of a `for` are not reads: they are worked out
    /// with the subject) and each input.
    subject_reads: Vec<Vec<Read>>,
    arm_prop_reads: Vec<Vec<Read>>,
    input_reads: Vec<Vec<Read>>,
    /// The slots saved as the person goes, in slot order: read from the
    /// slots' rows, not the bodies, and kept so a step on a plan with none
    /// asks nothing more than whether this is empty.
    saved: Vec<SlotId>,
    /// The slots the author marked `persist`, in slot order, each among
    /// `saved`: read from the slots' rows.
    persist: Vec<SlotId>,
    /// In a plan with a router, the root slots other than the router's
    /// whose type can keep an entry or a router value, in slot order: read
    /// from the type rows (`kept_slots`), not stored in the plan.
    kept: Vec<SlotId>,
    /// The exact work `nux_machine::tasks::given_moments` spends on this
    /// plan when an `arrive` lays given values: rows walked plus read lists
    /// plus task `when` and key instructions. Precomputed here so `lay_given`
    /// can hold it back in the step's budget before `given_kept` runs.
    given_moments_work: u32,
}

/// One thing a body reads that can change between steps: root state, what
/// is known, `now`, a component's own slot or prop by its position, or one
/// field of the environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Read {
    Slot(SlotId),
    Derive(DeriveId),
    /// A mutation's value, whether a send into it is out, or its failure.
    Mutation(MutationId),
    /// A read's answer, whether an ask of it is out, its failure, or
    /// whether it is current.
    Asked(ReadId),
    AppOpen,
    Clear,
    Resource(ResourceId),
    Fact(FactId),
    Now,
    Own(u16),
    Prop(u16),
    Env(EnvField),
    /// Whether a stack entry's presentation has settled (`e.presented`).
    EntryPresented,
}

impl Plan {
    /// Check a draft. What the plan needs is checked first, so a plan for a
    /// newer machine is refused with [`LoadError::Needs`] before any of its
    /// rows are read as this machine understands them.
    ///
    /// After the level, the plan's admitted size is measured, and every pass
    /// after that charges one work meter whose budget is a fixed multiple of
    /// that size: loading a plan never does more than
    /// [`LOAD_WORK_PER_UNIT`] units of work per unit of plan.
    ///
    /// This checks the tables. A new record's start runs the plan's code,
    /// which only the machine evaluates, so a host loads a plan through the
    /// machine's `load_plan`, which also works out that start and refuses a
    /// plan whose new record would fail ([`Problem::StartTrips`]).
    pub fn load(draft: Tables, provides: &Provides) -> Result<Plan, LoadError> {
        Self::load_with_limits(draft, provides, PlanLimits::mobile())
    }

    /// Loads a plan under the structural limits for `budget`.
    pub fn load_for_budget(
        draft: Tables,
        provides: &Provides,
        budget: crate::AdmissionBudget,
    ) -> Result<Plan, LoadError> {
        Self::load_with_limits(draft, provides, PlanLimits::for_budget(budget))
    }

    /// Loads a plan enforcing explicit structural [`PlanLimits`].
    pub fn load_with_limits(
        draft: Tables,
        provides: &Provides,
        limits: PlanLimits,
    ) -> Result<Plan, LoadError> {
        if draft.header.level > MACHINE_LEVEL {
            return Err(LoadError::Needs(Needs::Level {
                plan: draft.header.level,
                machine: MACHINE_LEVEL,
            }));
        }
        // A server program is for the server alone.
        if draft.header.kind == PlanKind::Server && !provides.server {
            return Err(LoadError::Needs(Needs::Server));
        }
        // Before any name is copied into an error.
        let size = check_size(&draft, limits).map_err(LoadError::Malformed)?;
        let mut meter = Meter::new(size);
        check_features(&draft, provides, &mut meter)?;
        check_needed_externs(&draft, provides, &mut meter)?;
        let res = load_checked(draft, limits, &mut meter);
        meter.finish(res).map_err(LoadError::Malformed)
    }

    /// Structural limits this plan was validated and loaded under.
    pub fn limits(&self) -> PlanLimits {
        self.limits
    }

    pub fn tables(&self) -> &Tables {
        &self.tables
    }

    /// The root's `on` event subscriptions, in source order.
    pub fn hearings(&self) -> &[crate::scene::Hearing] {
        &self.tables.hearings
    }

    /// Scene assets referenced by this plan's views, in deterministic order.
    pub fn assets(&self) -> &[crate::scene::SceneAsset] {
        &self.tables.assets
    }

    /// Per-component transition timing (`fade` and `custom`).
    pub fn transitions(&self) -> &[crate::scene::ComponentTransition] {
        &self.tables.transitions
    }

    /// Per-component transition timing for `component`, if any.
    pub fn transition(&self, component: ComponentId) -> Option<&crate::scene::ComponentTransition> {
        self.tables.transition(component)
    }

    /// Dynamic `shared-element=` declarations across components.
    pub fn shared_elements(&self) -> &[crate::scene::SharedElementRow] {
        &self.tables.shared_elements
    }

    /// Dynamic `shared-element=` declarations for `component`.
    pub fn shared_elements_of(&self, component: ComponentId) -> &[crate::scene::SharedElementRow] {
        self.tables.shared_elements_of(component)
    }

    /// Structured [`crate::FunctionTarget`] for extern `ext`, when answered by
    /// an App Tool backend function (`needs cloud, functions.<tool>.<fn>`).
    pub fn function_target(&self, ext: ExternId) -> Option<crate::FunctionTarget> {
        self.tables.function_target(ext)
    }

    /// All `(extern_name, FunctionTarget)` pairs declared in this plan, in
    /// extern table order.
    pub fn function_targets(&self) -> Vec<(&str, crate::FunctionTarget)> {
        self.tables.function_targets()
    }

    /// Whether an action presents: its body holds a `go`. An action that
    /// presents needs a client; one that needs a client may not present
    /// (it sends to a `client` declaration).
    pub fn presents(&self, action: ActionId) -> bool {
        self.marks.presents.get(action.index()).copied().unwrap_or(false)
    }

    /// Whether some `go` presents this route.
    pub fn goes_to(&self, route: RouteId) -> bool {
        self.marks.routes.get(route.index()).copied().unwrap_or(false)
    }

    /// Whether some told send names this declaration.
    pub fn writes_send(&self, ext: ExternId) -> bool {
        self.marks.sends.get(ext.index()).copied().unwrap_or(false)
    }

    /// Whether some `send into` sends `ext` into `mutation`.
    pub fn sends_into(&self, ext: ExternId, mutation: MutationId) -> bool {
        self.marks.sent_into.binary_search(&(ext, mutation)).is_ok()
    }

    pub(crate) fn sent_into_pairs(&self) -> &[(ExternId, MutationId)] {
        &self.marks.sent_into
    }

    pub fn name(&self) -> PlanName {
        self.name
    }

    /// What a derive reads, sorted and distinct.
    pub fn derive_reads(&self, derive: DeriveId) -> &[Read] {
        self.marks.derive_reads.get(derive.index()).map_or(&[], Vec::as_slice)
    }

    /// What a read's `when` and arguments read, sorted and distinct.
    pub fn ask_reads(&self, read: ReadId) -> &[Read] {
        self.marks.ask_reads.get(read.index()).map_or(&[], Vec::as_slice)
    }

    /// What the value a route gives a prop reads, sorted and distinct; empty
    /// for an action prop.
    pub fn prop_reads(&self, row: RoutePropId) -> &[Read] {
        self.marks.prop_reads.get(row.index()).map_or(&[], Vec::as_slice)
    }

    /// What the value a row of the router's stack gives a prop reads,
    /// sorted and distinct; empty for an action prop. The entry it is worked
    /// out for is not among them: it is worked out again for each entry.
    pub fn stack_prop_reads(&self, row: StackPropId) -> &[Read] {
        self.marks.stack_prop_reads.get(row.index()).map_or(&[], Vec::as_slice)
    }

    /// Whether the plan keeps its stack in a router slot, and which slot.
    pub fn router_slot(&self) -> Option<SlotId> {
        self.tables.router.map(|router| router.slot)
    }

    /// What a binding reads, sorted and distinct.
    pub fn binding_reads(&self, binding: BindingId) -> &[Read] {
        self.marks.binding_reads.get(binding.index()).map_or(&[], Vec::as_slice)
    }

    /// What a region's subject reads, sorted and distinct.
    pub fn subject_reads(&self, region: RegionId) -> &[Read] {
        self.marks.subject_reads.get(region.index()).map_or(&[], Vec::as_slice)
    }

    /// What the value an arm gives a prop reads of the region's component,
    /// sorted and distinct; empty for an action prop.
    pub fn arm_prop_reads(&self, row: ArmPropId) -> &[Read] {
        self.marks.arm_prop_reads.get(row.index()).map_or(&[], Vec::as_slice)
    }

    /// What an input reads, sorted and distinct.
    pub fn input_reads(&self, input: InputId) -> &[Read] {
        self.marks.input_reads.get(input.index()).map_or(&[], Vec::as_slice)
    }

    /// The arm a binding's object sits beneath, if any (`object_arms`).
    pub fn binding_under(&self, binding: BindingId) -> Option<ArmAt> {
        self.under.bindings.get(binding.index()).copied().flatten()
    }

    /// Whether a binding writes through its `binding_targets` alone (its
    /// object is one an element makes, or `ObjectId(0)` with `binding_targets`).
    /// Otherwise a binding writes the file's objects through the scene's
    /// addresses, and its targets beside them.
    pub fn binding_made(&self, binding: BindingId) -> bool {
        self.under.made.get(binding.index()).copied().unwrap_or(false)
    }

    /// The arm an input's object sits beneath, if any.
    pub fn input_under(&self, input: InputId) -> Option<ArmAt> {
        self.under.inputs.get(input.index()).copied().flatten()
    }

    /// The arm the object that holds a region sits beneath, if any: always
    /// an arm of an earlier region of the same component.
    pub fn region_under(&self, region: RegionId) -> Option<ArmAt> {
        self.under.regions.get(region.index()).copied().flatten()
    }

    /// The element that makes `object` of `component`, and the object's
    /// position among the element's objects, when one does: a search of a
    /// table sorted as the plan loaded.
    pub fn made_object(&self, component: ComponentId, object: ObjectId) -> Option<(ElementId, u32)> {
        self.made.made_as(component, object)
    }

    /// The elements an arm on the created route makes, in the order their
    /// objects take ids: its root, then each element under one of them, in
    /// row order. Empty for an arm with no content.
    pub fn arm_content(&self, arm: ArmId) -> &[ElementId] {
        let Some((start, len, ..)) = self.content.arms.get(arm.index()) else { return &[] };
        let end = start.saturating_add(*len) as usize;
        self.content.order.get(*start as usize..end).unwrap_or(&[])
    }

    /// How many ids an arm's content takes: one per object of its
    /// elements.
    pub fn content_size(&self, arm: ArmId) -> u64 {
        self.content.arms.get(arm.index()).map_or(0, |(_, _, ids, _)| *ids)
    }

    /// The id offset of the last root element (`ElementAt::Arm`) in an arm's
    /// content, from its first id.
    pub fn arm_last_root(&self, arm: ArmId) -> u64 {
        self.content.arms.get(arm.index()).map_or(0, |(_, _, _, last)| *last)
    }

    /// The arm whose content `element` is, and the ids the elements before
    /// it in that content take. `None` for content an instance makes.
    pub fn element_place(&self, element: ElementId) -> Option<(ArmId, u64)> {
        self.content.places.get(element.index()).copied().flatten()
    }

    /// The elements an instance of `component` makes when it is made, in
    /// the order their objects take ids: each made with the instance and
    /// each under one of them, in row order. Empty for a component with
    /// none.
    pub fn instance_content(&self, component: ComponentId) -> &[ElementId] {
        let Some((start, len, _)) = self.content.instances.get(component.index()) else { return &[] };
        let end = start.saturating_add(*len) as usize;
        self.content.instance_order.get(*start as usize..end).unwrap_or(&[])
    }

    /// How many ids an instance of `component` takes for the content made
    /// with it: one per object of its elements.
    pub fn instance_size(&self, component: ComponentId) -> u64 {
        self.content.instances.get(component.index()).map_or(0, |(_, _, ids)| *ids)
    }

    /// The ids the elements before `element` in its instance's content
    /// take. `None` for an arm's content.
    pub fn instance_place(&self, element: ElementId) -> Option<u64> {
        self.content.instance_places.get(element.index()).copied().flatten()
    }

    /// The top-level root elements (`ElementAt::Instance` and top-level
    /// `ElementAt::Arm` under `ObjectId(0)`) of `component`, in element order.
    /// Empty for a component with none.
    pub fn instance_roots(&self, component: ComponentId) -> &[ElementId] {
        let Some((start, len)) = self.content.instance_roots.get(component.index()) else {
            return &[];
        };
        let end = start.saturating_add(*len) as usize;
        self.content.root_elements.get(*start as usize..end).unwrap_or(&[])
    }

    /// The root index (`0..roots.len()`) of `element` when it is a top-level
    /// root element (`ElementAt::Instance` or top-level `ElementAt::Arm` under
    /// `ObjectId(0)`), or `None` otherwise.
    pub fn instance_root_index(&self, element: ElementId) -> Option<u32> {
        self.content.root_index.get(element.index()).copied().flatten()
    }

    /// Whether the placed arm `arm` gives `(root, position, property)` via
    /// either `site_constants` or `site_targets`, overriding the shown
    /// component's own constant or binding for that property.
    pub fn site_overrides(&self, arm: ArmId, root: u32, position: u32, property: u16) -> bool {
        self.site_overrides.contains(arm, root, position, property)
    }

    /// What one [`Plan::site_overrides`] binary search costs in budget units.
    pub fn site_override_steps(&self) -> u32 {
        self.site_overrides.steps()
    }

    /// When `component` is a rootless single-use wrapper (0 root elements and
    /// a single placed `RegionKind::Use` on `ObjectId(0)` showing a component),
    /// returns `(region_id, child_component)`.
    pub fn single_use_wrapper(&self, component: ComponentId) -> Option<(RegionId, ComponentId)> {
        self.single_use_wrappers.get(component.index()).copied().flatten()
    }

    /// The exit animation played when `element` is dropped, if it has one.
    pub fn element_exit(&self, element: ElementId) -> Option<ExitAnimationId> {
        self.element_exits.get(element.index()).copied().flatten()
    }

    /// The command-route `(MotionId, input_part_pos)` wired to `input`, when
    /// it drives a command-route animator instead of a file state machine.
    pub fn motion_input(&self, input: InputId) -> Option<(MotionId, u32)> {
        self.motion_inputs.get(input.index()).copied().flatten()
    }

    /// The command-route `(MotionId, trigger_part_pos)` wired to firing
    /// `trigger` on `object` of `component`, when it drives a command-route
    /// animator instead of a file state machine.
    pub fn motion_trigger(&self, component: ComponentId, object: ObjectId, trigger: StrId) -> Option<(MotionId, u32)> {
        let first = self.tables.motions.partition_point(|m| m.component < component);
        let motions = self.tables.motions_of(component);
        let wanted = self.tables.string(trigger)?;
        for (idx, motion) in motions.iter().enumerate() {
            let triggers = self
                .tables
                .motion_triggers
                .get(motion.triggers.start as usize..motion.triggers.end()? as usize)?;
            for row in triggers {
                if row.object == object && self.tables.string(row.trigger) == Some(wanted) {
                    let motion_id = MotionId(u32::try_from(first.checked_add(idx)?).ok()?);
                    return Some((motion_id, row.part));
                }
            }
        }
        None
    }

    /// Client `ReadId`s that `entry` waits for before starting (`UNIV-6488`),
    /// in ascending `ReadId` order.
    pub fn entry_client_reads(&self, entry: EntryId) -> Vec<ReadId> {
        self.tables
            .entry_wait_reads_of(entry)
            .map(|rows| rows.iter().map(|row| row.read).collect())
            .unwrap_or_default()
    }

    /// How `component` forwards inherited color/scheme into a mounted
    /// `Filled::Slot` child, precomputed once at metered load time.
    pub fn slot_placement_carrier(&self, component: ComponentId) -> SlotCarrierKind {
        self.slot_placement_carriers.get(component.index()).copied().unwrap_or(SlotCarrierKind::None)
    }

    /// Whether `component` is any synthetic slot placement/forwarding carrier.
    pub fn is_slot_placement_carrier(&self, component: ComponentId) -> bool {
        self.slot_placement_carrier(component) != SlotCarrierKind::None
    }

    /// The slots saved to the server as the person goes, in slot order.
    pub fn saved_slots(&self) -> &[SlotId] {
        &self.marks.saved
    }

    /// The slots the author marked `persist`, in slot order: each is among
    /// [`Plan::saved_slots`], and is given to a copy as the server last
    /// heard it, where a slot only the compiler saves is given as it stood
    /// when the Client Experience opened.
    pub fn persist_slots(&self) -> &[SlotId] {
        &self.marks.persist
    }

    /// In a plan with a router, the root slots other than the router's
    /// whose type can keep one of its entries or a router value, in slot
    /// order: worked out from the type rows when the plan loads. Where the
    /// record is whole, each entry kept in one outside a router value has
    /// an id below the router's next id, and each router value in one is a
    /// stack ([`Tables::largest_kept`]). Empty for a plan with no router.
    pub fn kept_slots(&self) -> &[SlotId] {
        &self.marks.kept
    }

    /// The exact work `nux_machine::tasks::given_moments` charges on this
    /// plan when an `arrive` lays given values.
    pub fn given_moments_work(&self) -> u32 {
        self.marks.given_moments_work
    }

    /// The stable text dump the name is a hash of.
    pub fn dump(&self) -> String {
        dump(&self.tables)
    }
}

/// Why a plan was refused.
#[derive(Clone, Debug, PartialEq)]
pub enum LoadError {
    /// The plan needs what this machine or host does not provide.
    Needs(Needs),
    /// The plan is malformed.
    Malformed(Malformed),
}

/// What a plan needs that is missing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Needs {
    Level { plan: u32, machine: u32 },
    Feature(String),
    /// An extern, by name and the place it runs, the host cannot perform.
    Extern { name: String, place: Place },
    /// A server program, loaded by a host that is not the server.
    Server,
}

/// A malformed plan: the table, row and field at fault, the offset in the
/// body for a code problem, and what is wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Malformed {
    pub table: Table,
    pub row: u32,
    pub field: &'static str,
    /// For a problem in a code body: the instruction's offset in the body.
    pub at: Option<u32>,
    pub problem: Problem,
}

/// A table, or pool, of the plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Table {
    Header,
    Types,
    Fields,
    Rules,
    EnumValues,
    Variants,
    VariantFields,
    Features,
    Slots,
    Derives,
    Actions,
    Writes,
    Components,
    Props,
    ComponentSlots,
    ComponentActions,
    Bindings,
    Regions,
    Arms,
    ObjectArms,
    Elements,
    ElementObjects,
    Constants,
    BindingTargets,
    SiteConstants,
    SiteTargets,
    ExitAnimations,
    ExitObjects,
    ExitConstants,
    ExitTargets,
    Faces,
    FaceSlots,
    Follows,
    FollowParts,
    FollowConstants,
    FollowTargets,
    Motions,
    MotionParts,
    MotionConstants,
    MotionTargets,
    MotionInputs,
    MotionTriggers,
    ArmProps,
    Handed,
    Inputs,
    EngineEvents,
    EventArguments,
    Routes,
    RouteProps,
    Router,
    StackRoutes,
    PathParams,
    Detents,
    StackProps,
    SwipeControls,
    SwipeSides,
    Islands,
    Anchors,
    Overlays,
    Handlers,
    Arguments,
    Entries,
    Exits,
    EntryWaitReads,
    Goal,
    Externs,
    Mutations,
    Refreshes,
    Reads,
    Prepared,
    Resources,
    Facts,
    Tasks,
    Hearings,
    Assets,
    Transitions,
    SharedElements,
    Strings,
    Code,
    Data,
}

impl Table {
    pub fn name(self) -> &'static str {
        match self {
            Table::Header => "header",
            Table::Types => "types",
            Table::Fields => "fields",
            Table::Rules => "rules",
            Table::EnumValues => "enum_values",
            Table::Variants => "variants",
            Table::VariantFields => "variant_fields",
            Table::Features => "features",
            Table::Slots => "slots",
            Table::Derives => "derives",
            Table::Actions => "actions",
            Table::Writes => "writes",
            Table::Components => "components",
            Table::Props => "props",
            Table::ComponentSlots => "component_slots",
            Table::ComponentActions => "component_actions",
            Table::Bindings => "bindings",
            Table::Regions => "regions",
            Table::Arms => "arms",
            Table::ObjectArms => "object_arms",
            Table::Elements => "elements",
            Table::ElementObjects => "element_objects",
            Table::Constants => "constants",
            Table::BindingTargets => "binding_targets",
            Table::SiteConstants => "site_constants",
            Table::SiteTargets => "site_targets",
            Table::ExitAnimations => "exit_animations",
            Table::ExitObjects => "exit_objects",
            Table::ExitConstants => "exit_constants",
            Table::ExitTargets => "exit_targets",
            Table::Faces => "faces",
            Table::FaceSlots => "face_slots",
            Table::Follows => "follows",
            Table::FollowParts => "follow_parts",
            Table::FollowConstants => "follow_constants",
            Table::FollowTargets => "follow_targets",
            Table::Motions => "motions",
            Table::MotionParts => "motion_parts",
            Table::MotionConstants => "motion_constants",
            Table::MotionTargets => "motion_targets",
            Table::MotionInputs => "motion_inputs",
            Table::MotionTriggers => "motion_triggers",
            Table::ArmProps => "arm_props",
            Table::Handed => "handed",
            Table::Inputs => "inputs",
            Table::EngineEvents => "engine_events",
            Table::EventArguments => "event_arguments",
            Table::Routes => "routes",
            Table::RouteProps => "route_props",
            Table::Router => "router",
            Table::StackRoutes => "stack_routes",
            Table::PathParams => "path_params",
            Table::Detents => "detents",
            Table::StackProps => "stack_props",
            Table::SwipeControls => "swipe_controls",
            Table::SwipeSides => "swipe_sides",
            Table::Islands => "islands",
            Table::Anchors => "anchors",
            Table::Overlays => "overlays",
            Table::Handlers => "handlers",
            Table::Arguments => "arguments",
            Table::Entries => "entries",
            Table::Exits => "exits",
            Table::EntryWaitReads => "entry_wait_reads",
            Table::Goal => "goal",
            Table::Externs => "externs",
            Table::Mutations => "mutations",
            Table::Refreshes => "refreshes",
            Table::Reads => "reads",
            Table::Prepared => "prepared",
            Table::Resources => "resources",
            Table::Facts => "facts",
            Table::Tasks => "tasks",
            Table::Hearings => "hearings",
            Table::Assets => "assets",
            Table::Transitions => "transitions",
            Table::SharedElements => "shared_elements",
            Table::Strings => "strings",
            Table::Code => "code",
            Table::Data => "data",
        }
    }
}

/// What is wrong with a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// A row, string, constant, local or code range that does not exist.
    OutOfRange,
    /// A number that is not finite.
    NotFinite,
    /// A table, string, constant or body past a fixed limit.
    TooLarge,
    /// A reference to a row of the wrong kind, such as parameters that are
    /// not a shape or an enum value of a type that is not an enum.
    WrongKind,
    /// A row inside a range that names another owner.
    NotOwned,
    /// The same slot listed twice in one action's writes, or a row that
    /// repeats one that must be distinct, such as an enum's word listed twice.
    Duplicate,
    /// An action's writes not listed in ascending slot order.
    OutOfOrder,
    /// A body that shares instructions with another body without being the
    /// same body: bodies are disjoint ranges of the code pool.
    Overlaps,
    /// A plan that needs more checking than its size allows: past
    /// [`LOAD_WORK_PER_UNIT`] times its admitted size, or, admitting it in
    /// the machine (field `admission`), past [`MAX_ADMISSION_WORK`].
    ///
    /// [`MAX_ADMISSION_WORK`]: crate::limits::MAX_ADMISSION_WORK
    TooMuchWork,
    /// A body or region that does not end in its `return` or region end.
    NoReturn,
    /// A `return` inside a region, or a region end outside one.
    MisplacedEnd,
    BackwardJump,
    /// A jump past the end of its body or region.
    JumpOutside,
    /// A jump into a region from outside it.
    JumpIntoRegion,
    /// A region that runs past its body's end.
    RegionOutside,
    /// Regions nested deeper than [`MAX_NESTING`].
    TooDeep,
    /// A read the body may not make: state, `now` or what is known in a
    /// starting value, or a parameter outside an action.
    ReadNotAllowed,
    /// A derive reading itself or a derive with a larger row number.
    ReadsLaterDerive,
    /// A derive or a read's `when` or arguments reading a read that is not
    /// worked out before it (`ReadRow::position`).
    ReadsLaterRead,
    /// A store in a starting value or a derive.
    StoreNotAllowed,
    /// A store to a slot the action does not list in its writes.
    StoreNotInWrites,
    /// A request (`go`, `back`, `dismiss`, `exit`, a send) outside an
    /// action's body, or inside a region.
    RequestNotAllowed,
    /// A handler whose arguments are not one per parameter of its action, a
    /// mutation's `then` that takes parameters, or a route's close action
    /// that takes parameters.
    WrongCount,
    /// An action whose body presents (`go`), can grow the router's stack
    /// (`push`, `replace` or `go` of the router, or a store of a handed
    /// router) or sends to a `client` declaration while its home is not
    /// `client`.
    HomeNeedsClient,
    /// An action whose home is not `client`, so it can run where the person
    /// is away, sends into a mutation whose `then` needs a client: the
    /// answer could only be dropped (the checker's `flow.owed`).
    AnswerNeedsClient,
    /// A send into a mutation through an extern whose answer type is not the
    /// mutation's type, or a told one, which has no answer type.
    AnswerMismatch,
    /// A read whose answer type is said twice, by its source and by the
    /// read, or by neither ([`crate::Tables::read_answer`]).
    ReadAnswer,
    /// A `parallel` mutation with a `then` action.
    ParallelThen,
    /// A told send through a source, or, in an Experience plan, a send
    /// into a mutation through one: there only reads ask a source.
    SourceSent,
    /// A call to a function that does not exist.
    UnknownFunction,
    StackUnderflow,
    /// Two paths reach one instruction with different stack depths, or a
    /// body ends with other than one value on its stack.
    StackMismatch,
    /// A body needing more than [`MAX_STACK`] values at once.
    StackTooDeep,
    /// A use of a time worked out from `now` that the machine trips on: two
    /// such times added, compared or taken one from the other, one taken
    /// from a fixed value, multiplied, divided, negated or given to `since`.
    TimeMisused,
    /// A use of a time worked out from `now` that keeps its value but not
    /// that it changes with time, in a derive or a condition, where the
    /// moment its answer changes is needed (`load_time.rs`).
    TimeDropped,
    /// An entry the server starts whose `do` needs a client and has no
    /// `within`: run or owe could only drop it, since nothing is owed
    /// without a deadline (the checker's `flow.owed`).
    NoDeadline,
    /// A starting value, or a derive over the starting values, that trips
    /// when a new record is made: past a size or work limit, or any other
    /// trip. Found by the machine's `load_plan`, which works out the start
    /// every new record of the plan has.
    StartTrips,
    /// A row with the same target as an earlier row of its component: two
    /// bindings on one property of one object, or a binding and an input
    /// (one writer per property), two inputs for one input of one object,
    /// two handlers for one event kind on one object, or two engine events
    /// for one event of one object.
    SameTarget,
    /// A component whose arms instance itself, directly or through others.
    Recursive,
    /// A property written by a binding that an animation in the scene pool
    /// also keys ([`crate::check_animated`]).
    Animated,
    /// What only a server program holds, in an Experience plan: an entry
    /// that answers a send, or an `answer`.
    ServerOnly,
    /// What a server program does not hold: a component, a route, a
    /// handler, a task, an exit, a goal, a read, a read to prepare, a slot
    /// saved as the person goes; an action that needs a client; a `go`, `back`, `dismiss` or `exit`; an
    /// entry that answers no send, or that has an `if`, a frequency, a
    /// `within`, an `else`, exits or goals, or is not `on api` on the server.
    NotOnServer,
    /// An `answer` in an action a server program's entry with no answer
    /// type reaches: nothing waits for that send's answer.
    NoAnswerType,
    /// An entry of a server program that answers a send another entry
    /// answers: the host finds an entry by that send's name, so a second
    /// one is never reached.
    AnsweredTwice,
    /// An `externs` row answered by steps whose place is not `server`:
    /// steps run only on Nuxie's server.
    StepsNotOnServer,
    /// In a server program, an `externs` row answered by steps whose name
    /// no entry answers: nothing would run them.
    StepsUnanswered,
    /// In a server program, an `externs` row whose name an entry answers
    /// and that is not answered by steps: the host would ask another for
    /// a name the program's own steps answer.
    NotSteps,
    /// An `externs` row answered by a library whose path is empty.
    EmptyPath,
    /// An `externs` row answered by a backend function whose place is not
    /// `server`.
    FunctionNotOnServer,
    /// An `externs` row answered by a backend function whose tool handle or
    /// function name is invalid.
    InvalidFunctionTarget,
    /// A goal whose event name is empty.
    EmptyEvent,
    /// A goal whose event name is a reserved internal lifecycle event.
    ReservedEvent,
    /// A slot saved as the person goes that is not part of the record.
    SavedOutsideRecord,
    /// A slot the author marked `persist` that is not saved as the person
    /// goes.
    PersistNotSaved,
    /// The `if` of an entry the server starts reads a resource only a client
    /// is handed: the server, which reads it, is never told it.
    ServerReadsClient,
    /// A plan with both `routes` and a router.
    BothRouteForms,
    /// A router function, or a row of the router's tables, in a plan with
    /// no router.
    NoRouter,
    /// What a plan with a router does not hold: `go`, `back` or `dismiss`.
    NotWithRouter,
    /// Code that uses a router value, a place or an entry other than by the
    /// router's functions: comparing one, joining one into text, putting
    /// one in a list or a record, keeping one in a local, giving one as an
    /// argument, returning one, or storing one anywhere but the router's
    /// slot; a router slot whose start is not the empty stack, or the empty
    /// stack made anywhere else.
    RouterMisused,
    /// A router slot saved as the person goes.
    RouterSaved,
    /// A router slot that is not part of the record.
    RouterOutsideRecord,
    /// A stack route nested under a row that is not an earlier row of
    /// `stack_routes`, so a chain never loops.
    ParentNotEarlier,
    /// A stack route nested under a row whose parameters it does not each
    /// fill: its `fills` are not one per parameter of the parent, or one
    /// names a position past its own parameters, so `open` could not fill
    /// the parent's page.
    ParentParamMissing,
    /// A stack route nested under none that says which of its parameters
    /// fill a parent's.
    FillsWithoutParent,
    /// A stack route whose chain, its own row and every row it is nested
    /// under, is longer than [`crate::limits::MAX_PRESENTED`]: `open`
    /// would present more than the stack may hold.
    ChainTooLong,
    /// An `on rest` entry with an `if`, a `within`, an `else`, exits or
    /// goals, or an action that needs a client; or a frequency other than
    /// every time for the shared row, or other than once for a task's own.
    NotAtRest,
    /// A second shared `on rest` entry started by the same side, or a second
    /// entry for one task.
    RestTwice,
    /// A task that can start a record through an entry that is not `on
    /// rest`.
    NoRest,
    /// A task that starts through another task's own `on rest` entry, or a
    /// task's own entry that its task does not start through.
    NotItsRest,
    /// A task marked her phone's that the server would judge to start a
    /// record: the server is never told what it reads.
    PhoneOnServer,
    /// A rule whose kind does not fit its field's type: `Required` on
    /// other than a text, a list or an optional; `Format` on other than a
    /// text or an optional text; `Least` or `Most` on other than a number,
    /// a text or a list, or the optional of one.
    RuleMisfit,
    /// A `Least` or `Most` of a text or a list that is not a whole number
    /// of at least 1.
    NotACount,
    /// A `Least` above the same field's `Most`.
    LeastAboveMost,
    /// A second rule of one kind on one field.
    RuleTwice,
    /// A `Valid` of a shape with no rule on any field it reads inward, or
    /// a `Problem` of a field with no rule.
    NoRule,
    /// A nested route row whose surface differs from its parent's, or an entry
    /// row whose `entry_surface` disagrees with its `starts` or `on` kind.
    SurfaceMismatch,
}

impl Problem {
    pub fn describe(self) -> &'static str {
        match self {
            Problem::OutOfRange => "is out of range",
            Problem::NotFinite => "is not a finite number",
            Problem::TooLarge => "is past a fixed limit",
            Problem::WrongKind => "names a row of the wrong kind",
            Problem::NotOwned => "holds a row that belongs to another",
            Problem::OutOfOrder => "lists its rows out of order",
            Problem::Overlaps => "shares instructions with another body",
            Problem::TooMuchWork => "needs more checking than its size allows",
            Problem::Duplicate => "lists the same slot twice",
            Problem::SameTarget => "has the same target as an earlier row",
            Problem::NoReturn => "does not end in its return",
            Problem::MisplacedEnd => "ends in the wrong place",
            Problem::BackwardJump => "jumps backward",
            Problem::JumpOutside => "jumps outside its body",
            Problem::JumpIntoRegion => "jumps into a region",
            Problem::RegionOutside => "has a region that runs past its end",
            Problem::TooDeep => "nests regions too deeply",
            Problem::ReadNotAllowed => "reads what it may not",
            Problem::ReadsLaterDerive => "reads a derive that is not computed before it",
            Problem::ReadsLaterRead => "reads a read that is not worked out before it",
            Problem::StoreNotAllowed => "stores in a body that may not store",
            Problem::StoreNotInWrites => "stores a slot it does not list in its writes",
            Problem::RequestNotAllowed => "makes a request where it may not",
            Problem::WrongCount => "gives a different number of arguments than it takes",
            Problem::HomeNeedsClient => "needs a client but its home is not client",
            Problem::AnswerNeedsClient => "sends into a mutation whose then needs a client from where no client may be",
            Problem::AnswerMismatch => "sends into a mutation through an extern whose answer is not its type",
            Problem::ReadAnswer => "has its answer type from both its source and itself, or from neither",
            Problem::ParallelThen => "is parallel and has a then action",
            Problem::SourceSent => "sends through a source, which only a read asks",
            Problem::UnknownFunction => "calls a function that does not exist",
            Problem::StackUnderflow => "pops more than its stack holds",
            Problem::StackMismatch => "has an inconsistent stack depth",
            Problem::StackTooDeep => "needs too deep a stack",
            Problem::TimeMisused => "uses a time worked out from now in a way the machine cannot follow",
            Problem::TimeDropped => "loses that a value changes with time where that is needed",
            Problem::NoDeadline => "is started by the server and needs a client with no within",
            Problem::StartTrips => "trips when a new record is made",
            Problem::Recursive => "instances its own component",
            Problem::Animated => "writes a property an animation keys",
            Problem::ServerOnly => "holds what only a server program holds",
            Problem::NotOnServer => "holds what a server program does not hold",
            Problem::NoAnswerType => "answers a send that has no answer type",
            Problem::AnsweredTwice => "answers a send another entry answers",
            Problem::StepsNotOnServer => "is answered by steps but is not a server row",
            Problem::StepsUnanswered => "is answered by steps that no entry answers",
            Problem::NotSteps => "has a name an entry answers but is not answered by steps",
            Problem::EmptyPath => "names a library by an empty path",
            Problem::FunctionNotOnServer => "is answered by a backend function but is not a server row",
            Problem::InvalidFunctionTarget => "names an invalid backend function target",
            Problem::EmptyEvent => "names an empty event",
            Problem::ReservedEvent => "names a reserved lifecycle event",
            Problem::SavedOutsideRecord => "is saved as the person goes but is not part of the record",
            Problem::PersistNotSaved => "is marked persist but is not saved as the person goes",
            Problem::ServerReadsClient => "is read by the server and reads a resource only a client is handed",
            Problem::BothRouteForms => "holds both routes and a router",
            Problem::NoRouter => "uses a router in a plan that has none",
            Problem::NotWithRouter => "is not held by a plan with a router",
            Problem::RouterMisused => "uses a router, a place or an entry where its type does not allow it",
            Problem::RouterSaved => "saves the router as the person goes",
            Problem::RouterOutsideRecord => "keeps the router outside the record",
            Problem::ParentNotEarlier => "is nested under a row that is not an earlier one",
            Problem::ParentParamMissing => "is nested under a row it does not fill every parameter of",
            Problem::FillsWithoutParent => "says which of its parameters fill a parent it is not nested under",
            Problem::ChainTooLong => "is nested more deeply than the stack can hold",
            Problem::NotAtRest => "starts at rest and holds what such an entry does not",
            Problem::RestTwice => "starts at rest where another entry already does, for its side or its task",
            Problem::NoRest => "starts a record through an entry that does not start at rest",
            Problem::NotItsRest => "starts at rest for a task that is not the one starting through it",
            Problem::PhoneOnServer => "reads her phone and would start a record on the server",
            Problem::RuleMisfit => "holds a rule that does not fit its field's type",
            Problem::NotACount => "holds a length or count that is not a whole number of at least 1",
            Problem::LeastAboveMost => "holds a least above its field's most",
            Problem::RuleTwice => "holds a second rule of one kind for one field",
            Problem::NoRule => "judges a value no rule is written for",
            Problem::SurfaceMismatch => "has a surface that disagrees with its parent or trigger",
        }
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Needs(Needs::Level { plan, machine }) => {
                write!(f, "the plan needs machine level {plan}; this machine is level {machine}")
            }
            LoadError::Needs(Needs::Feature(name)) => {
                write!(f, "the plan needs the feature {name:?}, which is not provided")
            }
            LoadError::Needs(Needs::Extern { name, place }) => {
                write!(f, "the plan needs the extern {name:?} on the {}, which is not provided", place.name())
            }
            LoadError::Needs(Needs::Server) => write!(f, "the plan is a server program, which only the server loads"),
            LoadError::Malformed(malformed) => fmt::Display::fmt(malformed, f),
        }
    }
}

impl fmt::Display for Malformed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} row {} field {}", self.table.name(), self.row, self.field)?;
        if let Some(at) = self.at {
            write!(f, " at {at}")?;
        }
        write!(f, " {}", self.problem.describe())
    }
}

fn row_number(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

/// Compact internal loader result; any [`Malformed`] error is stored out-of-line
/// in [`Meter`] so internal passes return `Result<T, ()>` instead of copying
/// 24-byte `Malformed` values across hundreds of `?` propagation sites.
pub(crate) type LoadResult<T> = Result<T, ()>;

#[cold]
#[inline(never)]
pub(crate) fn malformed(table: Table, row: usize, field: &'static str, problem: Problem) -> Malformed {
    Malformed {
        table,
        row: row_number(row),
        field,
        at: None,
        problem,
    }
}

#[cold]
#[inline(never)]
fn out_of_budget(table: Table, row: usize) -> Malformed {
    malformed(table, row, "work", Problem::TooMuchWork)
}

/// The loader's work meter. Created once the plan's size is admitted, with
/// [`LOAD_WORK_PER_UNIT`] units of work per unit of plan; every loop after
/// that charges it for what it touches (rows visited, instructions walked,
/// bytes compared or hashed, value units walked). Running out refuses the
/// plan, so a pass that does more work than expected costs a refusal on a
/// hostile plan, never unbounded work.
pub(crate) struct Meter {
    left: u64,
    err: Option<Malformed>,
}

impl Meter {
    pub(crate) fn new(size: u32) -> Meter {
        Meter {
            left: u64::from(size).saturating_mul(LOAD_WORK_PER_UNIT),
            err: None,
        }
    }

    /// Take `units` of work, or `false` once the budget is spent.
    #[inline(never)]
    pub(crate) fn take(&mut self, units: usize) -> bool {
        let units = u64::try_from(units).unwrap_or(u64::MAX);
        match self.left.checked_sub(units) {
            Some(left) => {
                self.left = left;
                true
            }
            None => {
                self.left = 0;
                false
            }
        }
    }

    /// The work left, for a test to read what one pass charged.
    #[cfg(test)]
    pub(crate) fn left(&self) -> u64 {
        self.left
    }

    #[cold]
    #[inline(never)]
    fn record_err(
        &mut self,
        table: Table,
        row: usize,
        field: &'static str,
        at: Option<usize>,
        problem: Problem,
    ) {
        self.err = Some(Malformed {
            table,
            row: row_number(row),
            field,
            at: at.map(row_number),
            problem,
        });
    }

    #[cold]
    #[inline]
    pub(crate) fn fail<T>(&mut self, table: Table, row: usize, field: &'static str, problem: Problem) -> LoadResult<T> {
        self.record_err(table, row, field, None, problem);
        Err(())
    }

    #[cold]
    #[inline]
    pub(crate) fn fail_at<T>(
        &mut self,
        table: Table,
        row: usize,
        field: &'static str,
        at: Option<usize>,
        problem: Problem,
    ) -> LoadResult<T> {
        self.record_err(table, row, field, at, problem);
        Err(())
    }

    #[inline(never)]
    pub(crate) fn need(&mut self, ok: bool, table: Table, row: usize, field: &'static str) -> LoadResult<()> {
        if ok {
            Ok(())
        } else {
            self.fail(table, row, field, Problem::OutOfRange)
        }
    }

    #[inline(never)]
    pub(crate) fn charge(&mut self, units: usize, table: Table, row: usize) -> LoadResult<()> {
        if self.take(units) {
            Ok(())
        } else {
            self.fail(table, row, "work", Problem::TooMuchWork)
        }
    }

    #[inline(never)]
    pub(crate) fn charge_load(&mut self, units: usize, table: Table, row: usize) -> Result<(), LoadError> {
        if self.take(units) {
            Ok(())
        } else {
            Err(LoadError::Malformed(out_of_budget(table, row)))
        }
    }

    #[cold]
    #[inline(never)]
    fn take_err(&mut self) -> Malformed {
        self.err.take().unwrap_or_else(|| out_of_budget(Table::Header, 0))
    }

    #[inline]
    pub(crate) fn finish<T>(&mut self, res: LoadResult<T>) -> Result<T, Malformed> {
        match res {
            Ok(v) => Ok(v),
            Err(()) => Err(self.take_err()),
        }
    }
}

fn load_checked(mut draft: Tables, limits: PlanLimits, meter: &mut Meter) -> LoadResult<Plan> {
    check_tables(&mut draft, meter, limits)?;
    check_scene_meta(&draft, meter)?;
    let (made, placed) = check_elements(&draft, meter)?;
    let under = object_arms(&draft, &made, meter)?;
    let content = content(&draft, meter)?;
    check_made_seats(&draft, &made, &content, meter)?;
    let (site_overrides, site_objects, single_use_wrappers) = check_site(&draft, &made, &content, meter, limits)?;
    let element_exits = check_exit_animations(&draft, meter)?;
    check_follows(&draft, &made, &content, &placed, &site_objects, meter)?;
    let motion_inputs = check_motions(&draft, &made, &placed, &site_objects, meter)?;
    let bodies = bodies(&draft, meter)?;
    let marks = check_bodies(&draft, &bodies, &made, &placed, &site_objects, meter)?;
    check_time(&draft, &bodies, meter)?;
    let slot_placement_carriers = check_slot_placement_carriers(&draft, meter)?;
    let Some(name) = metered_name(&draft, &mut meter.left) else {
        return meter.fail(Table::Header, 0, "work", Problem::TooMuchWork);
    };
    Ok(Plan {
        tables: draft,
        name,
        marks,
        under,
        made,
        content,
        site_overrides,
        single_use_wrappers,
        element_exits,
        motion_inputs,
        slot_placement_carriers,
        limits,
    })
}

/// The work of `n log n` comparisons, for a sort of `n` items.
pub(crate) fn sort_work(n: usize) -> usize {
    n.saturating_mul((usize::BITS.saturating_sub(n.leading_zeros())) as usize)
}

/// Precomputes how each component forwards inherited color/scheme into a
/// mounted `Filled::Slot` child once during metered plan loading so runtime
/// view steps never scan component names.
fn check_slot_placement_carriers(t: &Tables, meter: &mut Meter) -> LoadResult<Vec<SlotCarrierKind>> {
    let mut out = Vec::with_capacity(t.components.len());
    for (row_idx, comp) in t.components.iter().enumerate() {
        let name = t.string(comp.name).unwrap_or("");
        meter.charge(name.len().saturating_add(1), Table::Components, row_idx)?;
        let kind = if name.contains("$slot_ctx_") || name.contains("$slot_fwd_") {
            SlotCarrierKind::All
        } else {
            let candidate = if name.contains("$slot_scheme_dark_") {
                Some(SlotCarrierKind::ColorAndDark)
            } else if name.contains("$slot_scheme_light_") {
                Some(SlotCarrierKind::ColorAndLight)
            } else if name.contains("$slot_scheme_") {
                Some(SlotCarrierKind::ColorOnly)
            } else if name.contains("$slot_") && !name.contains("$slot_scoped_") {
                Some(SlotCarrierKind::All)
            } else {
                None
            };
            if let Some(carrier) = candidate {
                let regions = t
                    .regions_of(ComponentId(u32::try_from(row_idx).unwrap_or(u32::MAX)))
                    .unwrap_or(&[]);
                meter.charge(regions.len().saturating_add(1), Table::Components, row_idx)?;
                if regions.iter().any(|r| r.kind == RegionKind::Children) {
                    carrier
                } else {
                    SlotCarrierKind::None
                }
            } else {
                SlotCarrierKind::None
            }
        };
        out.push(kind);
    }
    Ok(out)
}

/// `Tables::word_order`: the rows of `enum_values`, each enum's own rows put
/// in the text order of their words. Worked out once, after every enum's
/// range and every row's name are checked, so the ranges do not overlap
/// and each row names a string. Sorting an enum's `n` words takes about
/// `search_steps(n)` rounds, and in a round each word is compared at a cost
/// of no more than its size, 1 and its bytes: that much is charged for each
/// enum, with a unit for each row. It holds 4 bytes for each row.
///
/// An enum's words are distinct: equal words sort side by side, so one more
/// pass, charged its size again, finds a word listed twice, and the later
/// row is refused (`Duplicate`). Every comparison of two enums by their
/// words (`Tables::same_values`) counts on it.
fn word_order(t: &Tables, meter: &mut Meter) -> LoadResult<Vec<EnumValueId>> {
    meter.charge(t.enum_values.len(), Table::EnumValues, 0)?;
    let mut order: Vec<EnumValueId> = (0..t.enum_values.len()).filter_map(|row| u32::try_from(row).ok()).map(EnumValueId).collect();
    for (row, kind) in t.types.iter().enumerate() {
        let TypeKind::Enum { values } = kind else {
            continue;
        };
        let Some(own) = values.end().and_then(|end| order.get_mut(values.start as usize..end as usize)) else {
            return meter.fail(Table::Types, row, "values", Problem::OutOfRange);
        };
        let size = own
            .iter()
            .map(|value| t.enum_values.get(value.index()).and_then(|v| t.string(v.name)).map_or(0, str::len).saturating_add(1))
            .fold(0usize, usize::saturating_add);
        meter.charge(size.saturating_mul(search_steps(own.len()).saturating_add(1)), Table::Types, row)?;
        t.order_words(own);
        meter.charge(size, Table::Types, row)?;
        for pair in own.windows(2) {
            let [one, other] = pair else {
                continue;
            };
            if t.word_at(*one) == t.word_at(*other) {
                return meter.fail(Table::EnumValues, one.index().max(other.index()), "name", Problem::Duplicate);
            }
        }
    }
    Ok(order)
}

/// `Tables::variant_order`: the rows of `variants`, each tagged enum's own rows
/// put in the text order of their variant names. Also checks that each tagged
/// enum's variant names are distinct and each variant's payload field names are
/// distinct.
fn variant_order(t: &Tables, meter: &mut Meter) -> LoadResult<Vec<VariantId>> {
    meter.charge(t.variants.len().saturating_add(t.variant_fields.len()), Table::Variants, 0)?;
    let mut order: Vec<VariantId> = (0..t.variants.len())
        .filter_map(|row| u32::try_from(row).ok())
        .map(VariantId)
        .collect();
    for (row, kind) in t.types.iter().enumerate() {
        let TypeKind::TaggedEnum { variants } = kind else {
            continue;
        };
        let Some(own) = variants.end().and_then(|end| order.get_mut(variants.start as usize..end as usize)) else {
            return meter.fail(Table::Types, row, "variants", Problem::OutOfRange);
        };
        let size = own
            .iter()
            .map(|variant| {
                t.variants
                    .get(variant.index())
                    .and_then(|v| t.string(v.name))
                    .map_or(0, str::len)
                    .saturating_add(1)
            })
            .fold(0usize, usize::saturating_add);
        meter.charge(size.saturating_mul(search_steps(own.len()).saturating_add(1)), Table::Types, row)?;
        t.order_variants(own);
        meter.charge(size, Table::Types, row)?;
        for pair in own.windows(2) {
            let [one, other] = pair else {
                continue;
            };
            if t.variant_name(*one) == t.variant_name(*other) {
                return meter.fail(Table::Variants, one.index().max(other.index()), "name", Problem::Duplicate);
            }
        }
    }
    // Check unique payload field names per variant.
    for (v_row, variant) in t.variants.iter().enumerate() {
        if variant.fields.len <= 1 {
            continue;
        }
        let mut field_ids: Vec<VariantFieldId> = variant.fields.iter().collect();
        let size = field_ids
            .iter()
            .map(|fid| {
                t.variant_fields
                    .get(fid.index())
                    .and_then(|f| t.string(f.name))
                    .map_or(0, str::len)
                    .saturating_add(1)
            })
            .fold(0usize, usize::saturating_add);
        meter.charge(size.saturating_mul(search_steps(field_ids.len()).saturating_add(1)), Table::Variants, v_row)?;
        crate::compact_sort::sort_by(&mut field_ids, |a, b| {
            let na = t.variant_fields.get(a.index()).and_then(|f| t.string(f.name));
            let nb = t.variant_fields.get(b.index()).and_then(|f| t.string(f.name));
            na.cmp(&nb)
        });
        meter.charge(size, Table::Variants, v_row)?;
        for pair in field_ids.windows(2) {
            let [one, other] = pair else {
                continue;
            };
            let na = t.variant_fields.get(one.index()).and_then(|f| t.string(f.name));
            let nb = t.variant_fields.get(other.index()).and_then(|f| t.string(f.name));
            if na == nb {
                return meter.fail(Table::VariantFields, one.index().max(other.index()), "name", Problem::Duplicate);
            }
        }
    }
    Ok(order)
}

/// Validates that the unified type graph across `Shape`, `TaggedEnum`, `List`,
/// `Optional`, and `Map` is acyclic (`Problem::Recursive`), that nominal
/// nesting depth across `Shape ∪ TaggedEnum` does not exceed
/// [`MAX_VALUE_DEPTH`], and that total container nesting depth does not exceed
/// `2 * MAX_VALUE_DEPTH + 2` (matching `load_router::MAX_TAG_DEPTH`) so every
/// recursive type walker stays bounded (`Problem::TooDeep`).
fn check_type_graph(t: &Tables, meter: &mut Meter) -> LoadResult<()> {
    const MAX_TOTAL_TYPE_DEPTH: u32 = MAX_VALUE_DEPTH.saturating_mul(2).saturating_add(2);
    let count = t.types.len();
    meter.charge(
        count
            .saturating_add(t.fields.len())
            .saturating_add(t.variants.len())
            .saturating_add(t.variant_fields.len()),
        Table::Types,
        0,
    )?;
    // 0 = unvisited, 1 = visiting, 2 = done
    let mut state = vec![0u8; count];
    let mut nominal_depth = vec![0u32; count];
    let mut total_depth = vec![0u32; count];
    let mut stack: Vec<(usize, bool)> = Vec::new();
    for start in 0..count {
        if state.get(start).copied().unwrap_or(2) != 0 {
            continue;
        }
        stack.push((start, false));
        while let Some((ty, expanded)) = stack.pop() {
            meter.charge(1, Table::Types, ty)?;
            if expanded {
                let (nom, tot) = match t.types.get(ty) {
                    Some(
                        TypeKind::Number
                        | TypeKind::Boolean
                        | TypeKind::Text
                        | TypeKind::Duration
                        | TypeKind::Moment
                        | TypeKind::Enum { .. },
                    )
                    | None => (0, 0),
                    Some(TypeKind::List(inner) | TypeKind::Optional(inner) | TypeKind::Map { value: inner, .. }) => (
                        nominal_depth.get(inner.index()).copied().unwrap_or(0),
                        total_depth.get(inner.index()).copied().unwrap_or(0).saturating_add(1),
                    ),
                    Some(TypeKind::Shape { fields, .. }) => {
                        let mut max_nom = 0u32;
                        let mut max_tot = 0u32;
                        for fid in fields.iter() {
                            if let Some(f) = t.fields.get(fid.index()) {
                                max_nom = max_nom.max(nominal_depth.get(f.ty.index()).copied().unwrap_or(0));
                                max_tot = max_tot.max(total_depth.get(f.ty.index()).copied().unwrap_or(0));
                            }
                        }
                        (max_nom.saturating_add(1), max_tot.saturating_add(1))
                    }
                    Some(TypeKind::TaggedEnum { variants }) => {
                        let mut max_nom = 0u32;
                        let mut max_tot = 0u32;
                        for vid in variants.iter() {
                            if let Some(v) = t.variants.get(vid.index()) {
                                for fid in v.fields.iter() {
                                    if let Some(f) = t.variant_fields.get(fid.index()) {
                                        max_nom = max_nom.max(nominal_depth.get(f.ty.index()).copied().unwrap_or(0));
                                        max_tot = max_tot.max(total_depth.get(f.ty.index()).copied().unwrap_or(0));
                                    }
                                }
                            }
                        }
                        (max_nom.saturating_add(1), max_tot.saturating_add(1))
                    }
                };
                if nom > MAX_VALUE_DEPTH || tot > MAX_TOTAL_TYPE_DEPTH {
                    return meter.fail(Table::Types, ty, "type", Problem::TooDeep);
                }
                if let Some(slot) = nominal_depth.get_mut(ty) {
                    *slot = nom;
                }
                if let Some(slot) = total_depth.get_mut(ty) {
                    *slot = tot;
                }
                if let Some(slot) = state.get_mut(ty) {
                    *slot = 2;
                }
                continue;
            }
            match state.get(ty).copied().unwrap_or(2) {
                2 => continue,
                1 => return meter.fail(Table::Types, ty, "type", Problem::Recursive),
                _ => {}
            }
            if let Some(slot) = state.get_mut(ty) {
                *slot = 1;
            }
            stack.push((ty, true));
            let mut visit_child = |child: TypeId| -> LoadResult<()> {
                let idx = child.index();
                match state.get(idx).copied().unwrap_or(2) {
                    1 => return meter.fail(Table::Types, ty, "type", Problem::Recursive),
                    0 => stack.push((idx, false)),
                    _ => {}
                }
                Ok(())
            };
            match t.types.get(ty) {
                Some(TypeKind::List(inner) | TypeKind::Optional(inner) | TypeKind::Map { value: inner, .. }) => {
                    visit_child(*inner)?;
                }
                Some(TypeKind::Shape { fields, .. }) => {
                    for fid in fields.iter() {
                        if let Some(f) = t.fields.get(fid.index()) {
                            visit_child(f.ty)?;
                        }
                    }
                }
                Some(TypeKind::TaggedEnum { variants }) => {
                    for vid in variants.iter() {
                        if let Some(v) = t.variants.get(vid.index()) {
                            for fid in v.fields.iter() {
                                if let Some(f) = t.variant_fields.get(fid.index()) {
                                    visit_child(f.ty)?;
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// Every named feature is provided. Each distinct name is looked up once,
/// however many rows repeat it.
fn check_features(t: &Tables, provides: &Provides, meter: &mut Meter) -> Result<(), LoadError> {
    meter.charge_load(t.strings.len(), Table::Features, 0)?;
    let mut looked_up = vec![false; t.strings.len()];
    for (row, feature) in t.features.iter().enumerate() {
        meter.charge_load(1, Table::Features, row)?;
        let (Some(name), Some(seen)) = (t.string(feature.name), looked_up.get_mut(feature.name.index())) else {
            return Err(LoadError::Malformed(malformed(
                Table::Features,
                row,
                "name",
                Problem::OutOfRange,
            )));
        };
        if *seen {
            continue;
        }
        *seen = true;
        let compared = name.len().saturating_add(1).saturating_mul(provides.features.len().max(1));
        meter.charge_load(compared, Table::Features, row)?;
        if !provides.has(name) {
            return Err(LoadError::Needs(Needs::Feature(name.to_owned())));
        }
    }
    Ok(())
}

/// The running total of a plan's admitted size.
struct Size {
    total: u32,
    max: u32,
    err: Option<Malformed>,
}

impl Size {
    fn new(max: u32) -> Self {
        Self { total: 0, max, err: None }
    }

    #[cold]
    #[inline(never)]
    fn fail(&mut self, table: Table, row: usize, field: &'static str, problem: Problem) -> LoadResult<()> {
        self.err = Some(malformed(table, row, field, problem));
        Err(())
    }

    /// Add `units` for `count` rows of `table` that start at row `first`;
    /// past `self.max` names the row where the total passed it.
    #[inline(never)]
    fn add(&mut self, table: Table, first: usize, count: usize, units: u32) -> LoadResult<()> {
        let room = self.max.saturating_sub(self.total);
        if units > room {
            let row = first.saturating_add((room as usize).min(count.saturating_sub(1)));
            return self.fail(table, row, "size", Problem::TooLarge);
        }
        self.total = self.total.saturating_add(units);
        Ok(())
    }

    #[inline(never)]
    fn rows(&mut self, table: Table, count: usize) -> LoadResult<()> {
        self.add(table, 0, count, u32::try_from(count).unwrap_or(u32::MAX))
    }

    #[inline(never)]
    fn text_measure(&mut self, table: Table, row: usize, field: &'static str, len: usize) -> LoadResult<()> {
        let m = Measure::text(len);
        if !m.admitted() {
            return self.fail(table, row, field, Problem::TooLarge);
        }
        self.add(table, row, 1, m.size)
    }

    #[inline(never)]
    fn constant_bytes(&mut self, table: Table, constants: &[crate::flow::ConstantRow]) -> LoadResult<()> {
        for (row, constant) in constants.iter().enumerate() {
            if let EngineValue::Bytes(bytes) = &constant.value {
                self.text_measure(table, row, "value", bytes.len())?;
            }
        }
        Ok(())
    }
}

/// The plan's admitted size: one unit per row and per instruction, and each
/// string and constant by its measure, so each one passes the size rule.
/// Measured before any row is read, and cheaply: each table is counted by
/// its length, and the walk over strings and constants stops as soon as the
/// total passes `limits.max_plan_size`, so it never does more than that much work.
/// This is the one pass before the meter, and it is bounded by the cap it
/// checks: every row it visits adds at least one unit.
#[inline(never)]
fn check_size(t: &Tables, limits: PlanLimits) -> Result<u32, Malformed> {
    let mut size = Size::new(limits.max_plan_size);
    match check_size_inner(t, &mut size) {
        Ok(()) => Ok(size.total),
        Err(()) => Err(size.err.unwrap_or_else(|| malformed(Table::Header, 0, "size", Problem::TooLarge))),
    }
}

fn check_size_inner(t: &Tables, size: &mut Size) -> LoadResult<()> {
    let counts_before_hearings = [
        (Table::Header, 1),
        (Table::Types, t.types.len()),
        (Table::Fields, t.fields.len()),
        (Table::Rules, t.rules.len()),
        (Table::EnumValues, t.enum_values.len()),
        (Table::Variants, t.variants.len()),
        (Table::VariantFields, t.variant_fields.len()),
        (Table::Features, t.features.len()),
        (Table::Slots, t.slots.len()),
        (Table::Derives, t.derives.len()),
        (Table::Actions, t.actions.len()),
        (Table::Writes, t.writes.len()),
        (Table::Components, t.components.len()),
        (Table::Props, t.props.len()),
        (Table::ComponentSlots, t.component_slots.len()),
        (Table::ComponentActions, t.component_actions.len()),
        (Table::Bindings, t.bindings.len()),
        (Table::Regions, t.regions.len()),
        (Table::Arms, t.arms.len()),
        (Table::ObjectArms, t.object_arms.len()),
        (Table::Elements, t.elements.len()),
        (Table::ElementObjects, t.element_objects.len()),
        (Table::Constants, t.constants.len()),
        (Table::BindingTargets, t.binding_targets.len()),
        (Table::SiteConstants, t.site_constants.len()),
        (Table::SiteTargets, t.site_targets.len()),
        (Table::ExitAnimations, t.exit_animations.len()),
        (Table::ExitObjects, t.exit_objects.len()),
        (Table::ExitConstants, t.exit_constants.len()),
        (Table::ExitTargets, t.exit_targets.len()),
        (Table::Faces, t.faces.len()),
        (Table::FaceSlots, t.face_slots.len()),
        (Table::Follows, t.follows.len()),
        (Table::FollowParts, t.follow_parts.len()),
        (Table::FollowConstants, t.follow_constants.len()),
        (Table::FollowTargets, t.follow_targets.len()),
        (Table::Motions, t.motions.len()),
        (Table::MotionParts, t.motion_parts.len()),
        (Table::MotionConstants, t.motion_constants.len()),
        (Table::MotionTargets, t.motion_targets.len()),
        (Table::MotionInputs, t.motion_inputs.len()),
        (Table::MotionTriggers, t.motion_triggers.len()),
        (Table::ArmProps, t.arm_props.len()),
        (Table::Handed, t.handed.len()),
        (Table::Inputs, t.inputs.len()),
        (Table::EngineEvents, t.engine_events.len()),
        (Table::EventArguments, t.event_arguments.len()),
        (Table::Routes, t.routes.len()),
        (Table::RouteProps, t.route_props.len()),
        (Table::Router, usize::from(t.router.is_some())),
        (Table::StackRoutes, t.stack_routes.len()),
        (Table::PathParams, t.path_params.len()),
        (Table::Detents, t.detents.len()),
        (Table::StackProps, t.stack_props.len()),
        (Table::SwipeControls, t.swipe_controls.len()),
        (Table::SwipeSides, t.swipe_sides.len()),
        (Table::Islands, t.islands.len()),
        (Table::Anchors, t.anchors.len()),
        (Table::Overlays, t.overlays.len()),
        (Table::Handlers, t.handlers.len()),
        (Table::Arguments, t.arguments.len()),
        (Table::Entries, t.entries.len()),
        (Table::Exits, t.exits.len()),
        (Table::EntryWaitReads, t.entry_wait_reads.len()),
        (Table::Goal, usize::from(t.goal.is_some())),
        (Table::Externs, t.externs.len()),
        (Table::Mutations, t.mutations.len()),
        (Table::Refreshes, t.refreshes.len()),
        (Table::Reads, t.reads.len()),
        (Table::Prepared, t.prepared.len()),
        (Table::Resources, t.resources.len()),
        (Table::Facts, t.facts.len()),
        (Table::Tasks, t.tasks.len()),
        (Table::Hearings, t.hearings.len()),
    ];
    for (table, count) in counts_before_hearings {
        size.rows(table, count)?;
    }
    for (row, hearing) in t.hearings.iter().enumerate() {
        size.text_measure(Table::Hearings, row, "event", hearing.event.len())?;
        for value in &hearing.values {
            size.text_measure(Table::Hearings, row, "values", value.len())?;
        }
    }
    size.rows(Table::Assets, t.assets.len())?;
    for (row, asset) in t.assets.iter().enumerate() {
        let path = match asset {
            crate::scene::SceneAsset::PlatformFont { .. } => None,
            crate::scene::SceneAsset::Font { path }
            | crate::scene::SceneAsset::Picture { path, .. }
            | crate::scene::SceneAsset::Video { path, .. }
            | crate::scene::SceneAsset::Script { path }
            | crate::scene::SceneAsset::Shader { path }
            | crate::scene::SceneAsset::Model3d { path }
            | crate::scene::SceneAsset::Audio { path } => Some(path.as_str()),
        };
        if let Some(path) = path {
            size.text_measure(Table::Assets, row, "path", path.len())?;
        }
    }
    for (table, count) in [
        (Table::Transitions, t.transitions.len()),
        (Table::SharedElements, t.shared_elements.len()),
        (Table::Code, t.code.len()),
    ] {
        size.rows(table, count)?;
    }
    for (row, text) in t.strings.iter().enumerate() {
        size.text_measure(Table::Strings, row, "text", text.len())?;
    }
    // A constant's bytes count as a text's.
    size.constant_bytes(Table::Constants, &t.constants)?;
    for (row, constant) in t.site_constants.iter().enumerate() {
        if let EngineValue::Bytes(bytes) = &constant.value {
            size.text_measure(Table::SiteConstants, row, "value", bytes.len())?;
        }
    }
    size.constant_bytes(Table::ExitConstants, &t.exit_constants)?;
    size.constant_bytes(Table::FollowConstants, &t.follow_constants)?;
    size.constant_bytes(Table::MotionConstants, &t.motion_constants)?;
    for (row, value) in t.data.iter().enumerate() {
        let Some(measure) = value.measure() else {
            return size.fail(Table::Data, row, "value", Problem::TooLarge);
        };
        size.add(Table::Data, row, 1, measure.size)?;
    }
    Ok(())
}

/// Whether row `row` lies inside `range` (start, len).
pub(crate) fn inside(row: usize, start: u32, len: u32) -> bool {
    let end = (start as usize).saturating_add(len as usize);
    row >= start as usize && row < end
}

/// Validates one [`crate::scene::TimingHalf`].
pub(crate) fn check_timing_half(
    half: crate::scene::TimingHalf,
    table: Table,
    row: usize,
    field: &'static str,
    meter: &mut Meter,
) -> LoadResult<()> {
    use crate::scene::TimingCurve;
    if half.duration_ms == 0 {
        return meter.fail(table, row, field, Problem::OutOfRange);
    }
    match half.curve {
        TimingCurve::CubicBezier([x1, y1, x2, y2]) => {
            if ![x1, y1, x2, y2].iter().all(|v| v.is_finite()) {
                return meter.fail(table, row, field, Problem::NotFinite);
            }
            if !(0.0..=1.0).contains(&x1) || !(0.0..=1.0).contains(&x2) {
                return meter.fail(table, row, field, Problem::OutOfRange);
            }
        }
        TimingCurve::SpringBounce { duration_ms, bounce } => {
            if !bounce.is_finite() {
                return meter.fail(table, row, field, Problem::NotFinite);
            }
            if duration_ms == 0 || duration_ms != half.duration_ms || !(-1.0..=1.0).contains(&bounce) {
                return meter.fail(table, row, field, Problem::OutOfRange);
            }
        }
        TimingCurve::SpringPhysics { stiffness, damping, mass } => {
            if ![stiffness, damping, mass].iter().all(|v| v.is_finite()) {
                return meter.fail(table, row, field, Problem::NotFinite);
            }
            if stiffness <= 0.0 || damping <= 0.0 || mass <= 0.0 {
                return meter.fail(table, row, field, Problem::OutOfRange);
            }
        }
    }
    Ok(())
}

/// Validates a [`crate::scene::PresentationTiming`].
pub(crate) fn check_presentation_timing(
    timing: crate::scene::PresentationTiming,
    table: Table,
    row: usize,
    field: &'static str,
    meter: &mut Meter,
) -> LoadResult<()> {
    check_timing_half(timing.enter, table, row, field, meter)?;
    check_timing_half(timing.exit, table, row, field, meter)
}

/// Checks `hearings`, `assets`, `transitions`, and `shared_elements` metadata tables.
fn check_scene_meta(t: &Tables, meter: &mut Meter) -> LoadResult<()> {
    for (row, hearing) in t.hearings.iter().enumerate() {
        meter.charge(1usize.saturating_add(hearing.values.len()), Table::Hearings, row)?;
    }
    for (row, _asset) in t.assets.iter().enumerate() {
        meter.charge(1, Table::Assets, row)?;
    }
    let mut prev_component: Option<ComponentId> = None;
    for (row, transition) in t.transitions.iter().enumerate() {
        meter.charge(1, Table::Transitions, row)?;
        if transition.component.index() >= t.components.len() {
            return meter.fail(Table::Transitions, row, "component", Problem::OutOfRange);
        }
        if let Some(prev) = prev_component {
            if transition.component == prev {
                return meter.fail(Table::Transitions, row, "component", Problem::Duplicate);
            }
            if transition.component < prev {
                return meter.fail(Table::Transitions, row, "component", Problem::OutOfOrder);
            }
        }
        prev_component = Some(transition.component);
        check_presentation_timing(transition.timing, Table::Transitions, row, "timing", meter)?;
    }
    let mut prev_shared_comp: Option<ComponentId> = None;
    for (row, shared) in t.shared_elements.iter().enumerate() {
        meter.charge(1, Table::SharedElements, row)?;
        if shared.component.index() >= t.components.len() {
            return meter.fail(Table::SharedElements, row, "component", Problem::OutOfRange);
        }
        if prev_shared_comp.is_some_and(|prev| shared.component < prev) {
            return meter.fail(Table::SharedElements, row, "component", Problem::OutOfOrder);
        }
        prev_shared_comp = Some(shared.component);
        match shared.target {
            crate::scene::SharedElementTarget::Element(element) => {
                match t.elements.get(element.index()) {
                    Some(el) if el.component == shared.component => {}
                    Some(_) => return meter.fail(Table::SharedElements, row, "target", Problem::NotOwned),
                    None => return meter.fail(Table::SharedElements, row, "target", Problem::OutOfRange),
                }
                if shared.transferable.is_some() {
                    return meter.fail(Table::SharedElements, row, "transferable", Problem::WrongKind);
                }
            }
            crate::scene::SharedElementTarget::Use(arm) => {
                match t.arms.get(arm.index()) {
                    Some(arm_row) => {
                        match t.regions.get(arm_row.region.index()) {
                            Some(reg) if reg.component != shared.component => {
                                return meter.fail(Table::SharedElements, row, "target", Problem::NotOwned);
                            }
                            Some(_) => {}
                            None => return meter.fail(Table::SharedElements, row, "target", Problem::OutOfRange),
                        }
                        if !matches!(arm_row.shows, Shows::Component { .. }) {
                            return meter.fail(Table::SharedElements, row, "target", Problem::WrongKind);
                        }
                    }
                    None => return meter.fail(Table::SharedElements, row, "target", Problem::OutOfRange),
                }
                if let Some(trans) = shared.transferable
                    && trans.index() >= t.components.len()
                {
                    return meter.fail(Table::SharedElements, row, "transferable", Problem::OutOfRange);
                }
            }
        }
        match shared.key {
            crate::scene::SharedElementKey::Static(s) => {
                if s.index() >= t.strings.len() {
                    return meter.fail(Table::SharedElements, row, "key", Problem::OutOfRange);
                }
            }
            crate::scene::SharedElementKey::Binding(b) => match t.bindings.get(b.index()) {
                Some(binding) if binding.component == shared.component => {}
                Some(_) => return meter.fail(Table::SharedElements, row, "key", Problem::NotOwned),
                None => return meter.fail(Table::SharedElements, row, "key", Problem::OutOfRange),
            },
        }
        if let Some(corners) = shared.plain_corners {
            if !corners.iter().all(|c| c.is_finite()) {
                return meter.fail(Table::SharedElements, row, "plain_corners", Problem::NotFinite);
            }
            if !corners.iter().all(|c| *c >= 0.0) {
                return meter.fail(Table::SharedElements, row, "plain_corners", Problem::OutOfRange);
            }
        }
        if let Some(pose) = shared.rest_pose
            && !pose.iter().flatten().all(|v| v.is_finite())
        {
            return meter.fail(Table::SharedElements, row, "rest_pose", Problem::NotFinite);
        }
    }
    Ok(())
}

/// Every row's references, ranges and constants. Once the enums' rows are
/// checked it works out `word_order` ([`word_order`]), which the checks
/// after it read whenever they ask whether a value fits a type.
fn check_tables(draft: &mut Tables, meter: &mut Meter, limits: PlanLimits) -> LoadResult<()> {
    let t: &Tables = draft;
    let strings = t.strings.len();
    let types = t.types.len();

    meter.need(t.header.app.index() < strings, Table::Header, 0, "app")?;
    meter.need(t.header.experience.index() < strings, Table::Header, 0, "experience")?;

    for (row, kind) in t.types.iter().enumerate() {
        meter.charge(1, Table::Types, row)?;
        match kind {
            TypeKind::Number
            | TypeKind::Boolean
            | TypeKind::Text
            | TypeKind::Duration
            | TypeKind::Moment => {}
            TypeKind::Enum { values } => {
                meter.need(values.within(t.enum_values.len()), Table::Types, row, "values")?;
                for value in values.iter() {
                    meter.charge(1, Table::Types, row)?;
                    let owned = t.enum_values.get(value.index()).is_some_and(|v| v.of.index() == row);
                    if !owned {
                        return meter.fail(Table::Types, row, "values", Problem::NotOwned);
                    }
                }
            }
            TypeKind::Shape { fields, label } => {
                if let Some(label) = label {
                    meter.need(label.index() < strings, Table::Types, row, "label")?;
                }
                meter.need(fields.within(t.fields.len()), Table::Types, row, "fields")?;
                for field in fields.iter() {
                    meter.charge(1, Table::Types, row)?;
                    let owned = t.fields.get(field.index()).is_some_and(|f| f.shape.index() == row);
                    if !owned {
                        return meter.fail(Table::Types, row, "fields", Problem::NotOwned);
                    }
                }
            }
            TypeKind::List(item) | TypeKind::Optional(item) => {
                meter.need(item.index() < types, Table::Types, row, "of")?;
            }
            TypeKind::Map { key, value } => {
                meter.need(key.index() < types, Table::Types, row, "key")?;
                meter.need(value.index() < types, Table::Types, row, "value")?;
                if !matches!(t.type_kind(*key), Some(TypeKind::Enum { .. })) {
                    return meter.fail(Table::Types, row, "key", Problem::WrongKind);
                }
            }
            TypeKind::TaggedEnum { variants } => {
                if variants.len == 0 {
                    return meter.fail(Table::Types, row, "variants", Problem::WrongCount);
                }
                meter.need(variants.within(t.variants.len()), Table::Types, row, "variants")?;
                for variant in variants.iter() {
                    meter.charge(1, Table::Types, row)?;
                    let owned = t.variants.get(variant.index()).is_some_and(|v| v.enum_ty.index() == row);
                    if !owned {
                        return meter.fail(Table::Types, row, "variants", Problem::NotOwned);
                    }
                }
            }
        }
    }

    // Each field and enum value belongs to a type of the right kind, and
    // lies inside that type's range: the types loop above checked the other
    // direction.
    for (row, field) in t.fields.iter().enumerate() {
        meter.charge(1, Table::Fields, row)?;
        meter.need(field.shape.index() < types, Table::Fields, row, "shape")?;
        meter.need(field.name.index() < strings, Table::Fields, row, "name")?;
        meter.need(field.ty.index() < types, Table::Fields, row, "type")?;
        if let Some(label) = field.label {
            meter.need(label.index() < strings, Table::Fields, row, "label")?;
        }
        match t.type_kind(field.shape) {
            Some(TypeKind::Shape { fields, .. }) if inside(row, fields.start, fields.len) => {}
            Some(TypeKind::Shape { .. }) => return meter.fail(Table::Fields, row, "shape", Problem::NotOwned),
            _ => return meter.fail(Table::Fields, row, "shape", Problem::WrongKind),
        }
    }
    check_rule_rows(t, meter)?;
    for (row, value) in t.enum_values.iter().enumerate() {
        meter.charge(1, Table::EnumValues, row)?;
        meter.need(value.of.index() < types, Table::EnumValues, row, "of")?;
        meter.need(value.name.index() < strings, Table::EnumValues, row, "name")?;
        match t.type_kind(value.of) {
            Some(TypeKind::Enum { values }) if inside(row, values.start, values.len) => {}
            Some(TypeKind::Enum { .. }) => return meter.fail(Table::EnumValues, row, "of", Problem::NotOwned),
            _ => return meter.fail(Table::EnumValues, row, "of", Problem::WrongKind),
        }
    }
    let order = word_order(t, meter)?;
    for (row, variant) in t.variants.iter().enumerate() {
        meter.charge(1, Table::Variants, row)?;
        meter.need(variant.enum_ty.index() < types, Table::Variants, row, "enum_ty")?;
        meter.need(variant.name.index() < strings, Table::Variants, row, "name")?;
        match t.type_kind(variant.enum_ty) {
            Some(TypeKind::TaggedEnum { variants }) if inside(row, variants.start, variants.len) => {}
            Some(TypeKind::TaggedEnum { .. }) => return meter.fail(Table::Variants, row, "enum_ty", Problem::NotOwned),
            _ => return meter.fail(Table::Variants, row, "enum_ty", Problem::WrongKind),
        }
        meter.need(variant.fields.within(t.variant_fields.len()), Table::Variants, row, "fields")?;
        for field in variant.fields.iter() {
            meter.charge(1, Table::Variants, row)?;
            let owned = t.variant_fields.get(field.index()).is_some_and(|f| f.variant.index() == row);
            if !owned {
                return meter.fail(Table::Variants, row, "fields", Problem::NotOwned);
            }
        }
    }
    for (row, field) in t.variant_fields.iter().enumerate() {
        meter.charge(1, Table::VariantFields, row)?;
        meter.need(field.variant.index() < t.variants.len(), Table::VariantFields, row, "variant")?;
        meter.need(field.name.index() < strings, Table::VariantFields, row, "name")?;
        meter.need(field.ty.index() < types, Table::VariantFields, row, "type")?;
        let owned = t
            .variants
            .get(field.variant.index())
            .is_some_and(|v| inside(row, v.fields.start, v.fields.len));
        if !owned {
            return meter.fail(Table::VariantFields, row, "variant", Problem::NotOwned);
        }
    }
    let variants_ordered = variant_order(t, meter)?;
    check_type_graph(t, meter)?;
    draft.word_order = order;
    draft.variant_order = variants_ordered;
    let t: &Tables = draft;
    for (row, slot) in t.slots.iter().enumerate() {
        meter.charge(1, Table::Slots, row)?;
        meter.need(slot.name.index() < strings, Table::Slots, row, "name")?;
        meter.need(slot.ty.index() < types, Table::Slots, row, "type")?;
        // What is saved as the person goes is a part of the record.
        if slot.saved && !slot.in_record {
            return meter.fail(Table::Slots, row, "saved", Problem::SavedOutsideRecord);
        }
        // What the author marked `persist` is saved as the person goes, and
        // so a part of the record.
        if slot.persist && !slot.saved {
            return meter.fail(Table::Slots, row, "persist", Problem::PersistNotSaved);
        }
    }
    for (row, derive) in t.derives.iter().enumerate() {
        meter.charge(1, Table::Derives, row)?;
        meter.need(derive.name.index() < strings, Table::Derives, row, "name")?;
        meter.need(derive.ty.index() < types, Table::Derives, row, "type")?;
    }
    for (row, action) in t.actions.iter().enumerate() {
        meter.charge(1, Table::Actions, row)?;
        meter.need(action.name.index() < strings, Table::Actions, row, "name")?;
        meter.need(action.params.index() < types, Table::Actions, row, "params")?;
        if !matches!(t.type_kind(action.params), Some(TypeKind::Shape { .. })) {
            return meter.fail(Table::Actions, row, "params", Problem::WrongKind);
        }
        meter.need(action.writes.within(t.writes.len()), Table::Actions, row, "writes")?;
        // In strictly ascending slot order, so a store's slot is found by
        // binary search and a duplicate sits next to its twin.
        let mut previous: Option<SlotId> = None;
        for write in action.writes.iter() {
            meter.charge(1, Table::Actions, row)?;
            let Some(write) = t.writes.get(write.index()) else {
                return meter.fail(Table::Actions, row, "writes", Problem::OutOfRange);
            };
            if write.action.index() != row {
                return meter.fail(Table::Actions, row, "writes", Problem::NotOwned);
            }
            match previous {
                Some(before) if before == write.slot => {
                    return meter.fail(Table::Actions, row, "writes", Problem::Duplicate);
                }
                Some(before) if before > write.slot => {
                    return meter.fail(Table::Actions, row, "writes", Problem::OutOfOrder);
                }
                _ => {}
            }
            previous = Some(write.slot);
        }
    }
    for (row, write) in t.writes.iter().enumerate() {
        meter.charge(1, Table::Writes, row)?;
        meter.need(write.action.index() < t.actions.len(), Table::Writes, row, "action")?;
        meter.need(write.slot.index() < t.slots.len(), Table::Writes, row, "slot")?;
        let owned = t
            .actions
            .get(write.action.index())
            .is_some_and(|action| inside(row, action.writes.start, action.writes.len));
        if !owned {
            return meter.fail(Table::Writes, row, "action", Problem::NotOwned);
        }
    }
    check_flow(t, meter, limits)?;
    check_router_rows(t, meter)?;
    check_router_handing(t, meter)?;
    check_extern_rows(t, meter, limits)?;
    check_known_rows(t, meter)?;
    Ok(())
}

/// Which body is being checked, and so what it may read and store.
#[derive(Clone, Copy)]
pub(crate) enum Owner {
    SlotStart,
    /// A body worked out again in each pass over the derives: a derive's
    /// body, or a read's arguments or its `when`. Each reads the root's
    /// state and what is known, only what is worked out before it in the
    /// pass ([`Among::before`]), and is read again as time passes.
    Worked(Among),
    Action(ActionId),
    /// An argument of this handler.
    Argument(HandlerId),
    /// The starting value of one of this component's own slots.
    OwnStart(ComponentId),
    /// One of this component's own actions.
    ComponentAction(ComponentId, ComponentActionId),
    /// A binding of this component.
    Binding(ComponentId),
    /// The subject of a region of this component.
    Subject(ComponentId),
    /// The key of a `for`: reads the item and constants only.
    Key,
    /// The value an arm of a region of this component gives a prop, or a
    /// value it hands ahead with an action, with the parameters it may
    /// read: the item and index in a `for`, none otherwise.
    ArmProp(ComponentId, usize),
    /// An input of this component.
    Input(ComponentId),
    /// An argument of this engine event.
    EventArgument(EngineEventId),
    /// The value a route gives a value prop.
    RouteProp,
    /// The value a row of the router's stack gives a value prop: as a
    /// route's, with the entry it is worked out for as its one parameter.
    StackProp,
    /// An exit condition, or a task's `when`, key, moment or waiting
    /// condition.
    Condition,
    /// An entry's `if` or a goal's condition: read with no record, so it
    /// reads no state, no `pending` and no parameters.
    Outside,
}

/// Where a body stands in a pass over the derives: a derive's body at the
/// derive's row, or a read's `when` and arguments at the read's position
/// (how many derives come before it).
#[derive(Clone, Copy)]
pub(crate) enum Among {
    Derive(DeriveId),
    Read(ReadId),
}

impl Among {
    /// Whether `self` is worked out before `other` in a pass over the
    /// derives. The derives in row order; a read after the derives before
    /// its position and before the rest; the reads in row order, since
    /// their positions never fall.
    fn before(self, other: Among, t: &Tables) -> bool {
        match (self, other) {
            (Among::Derive(derive), Among::Derive(other)) => derive.0 < other.0,
            (Among::Derive(derive), Among::Read(read)) => derive.0 < position(t, read),
            (Among::Read(read), Among::Derive(derive)) => position(t, read) <= derive.0,
            (Among::Read(read), Among::Read(other)) => read.0 < other.0,
        }
    }
}

/// One row's reference to a code body.
pub(crate) struct Reference {
    pub(crate) code: Code,
    pub(crate) owner: Owner,
    pub(crate) table: Table,
    pub(crate) row: usize,
    pub(crate) field: &'static str,
}

/// What the time check asks of a body (`load_time`): a horizon, where the
/// moment its answer changes by time alone is needed (a derive, a watched
/// condition), or a snapshot, read once when it runs.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Time {
    Horizon,
    Snapshot,
}

impl Reference {
    /// The one place each body kind's time rule is decided. A derive, an
    /// exit's condition, a task's `when`, key and moment (a moment is read
    /// once and kept, but may not lose a mark on the way), and a read's
    /// `when` and arguments (the moment either changes is when the machine
    /// wakes to look again) need a horizon. Everything else is read once when it
    /// runs: a slot's start, an action, a handler's argument, an entry's
    /// `if`, and a component's own slots' starts, own actions, bindings and
    /// the values its routes give its props.
    pub(crate) fn time(&self) -> Time {
        match self.owner {
            Owner::Worked(_) | Owner::Condition => Time::Horizon,
            _ => Time::Snapshot,
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn fail<T>(&self, meter: &mut Meter, at: Option<usize>, problem: Problem) -> LoadResult<T> {
        meter.fail_at(self.table, self.row, self.field, at, problem)
    }
}

/// Every body the plan holds, one reference per row that runs one, in table
/// and row order (the derives in row order among them). The one list every
/// check of code runs over (`check_bodies` and `load_time::check_time`), so
/// a body kind added here reaches every checker.
pub(crate) fn bodies(t: &Tables, meter: &mut Meter) -> LoadResult<Vec<Reference>> {
    let count = t
        .slots
        .len()
        .saturating_add(t.derives.len())
        .saturating_add(t.actions.len())
        .saturating_add(t.arguments.len())
        .saturating_add(t.component_slots.len())
        .saturating_add(t.component_actions.len())
        .saturating_add(t.bindings.len())
        .saturating_add(t.route_props.len())
        .saturating_add(t.stack_props.len())
        .saturating_add(t.regions.len().saturating_mul(2))
        .saturating_add(t.arm_props.len())
        .saturating_add(t.handed.len())
        .saturating_add(t.inputs.len())
        .saturating_add(t.event_arguments.len())
        .saturating_add(t.exits.len())
        .saturating_add(t.entries.len())
        .saturating_add(t.tasks.len().saturating_mul(4))
        .saturating_add(t.reads.len().saturating_mul(2));
    meter.charge(sort_work(count).saturating_add(count), Table::Code, 0)?;
    let mut references = Vec::with_capacity(count);
    for (row, slot) in t.slots.iter().enumerate() {
        references.push(Reference {
            code: slot.start,
            owner: Owner::SlotStart,
            table: Table::Slots,
            row,
            field: "start",
        });
    }
    for (row, derive) in t.derives.iter().enumerate() {
        references.push(Reference {
            code: derive.body,
            owner: Owner::Worked(Among::Derive(DeriveId(row_number(row)))),
            table: Table::Derives,
            row,
            field: "body",
        });
    }
    for (row, action) in t.actions.iter().enumerate() {
        references.push(Reference {
            code: action.body,
            owner: Owner::Action(ActionId(row_number(row))),
            table: Table::Actions,
            row,
            field: "body",
        });
    }
    for (row, argument) in t.arguments.iter().enumerate() {
        references.push(Reference {
            code: argument.body,
            owner: Owner::Argument(argument.handler),
            table: Table::Arguments,
            row,
            field: "body",
        });
    }
    for (row, slot) in t.component_slots.iter().enumerate() {
        references.push(Reference {
            code: slot.start,
            owner: Owner::OwnStart(slot.component),
            table: Table::ComponentSlots,
            row,
            field: "start",
        });
    }
    for (row, action) in t.component_actions.iter().enumerate() {
        references.push(Reference {
            code: action.body,
            owner: Owner::ComponentAction(action.component, ComponentActionId(row_number(row))),
            table: Table::ComponentActions,
            row,
            field: "body",
        });
    }
    for (row, binding) in t.bindings.iter().enumerate() {
        references.push(Reference {
            code: binding.value,
            owner: Owner::Binding(binding.component),
            table: Table::Bindings,
            row,
            field: "value",
        });
    }
    for (row, fill) in t.route_props.iter().enumerate() {
        if let Fill::Value(code) = fill.fill {
            references.push(Reference {
                code,
                owner: Owner::RouteProp,
                table: Table::RouteProps,
                row,
                field: "value",
            });
        }
    }
    for (row, fill) in t.stack_props.iter().enumerate() {
        if let Fill::Value(code) = fill.fill {
            references.push(Reference {
                code,
                owner: Owner::StackProp,
                table: Table::StackProps,
                row,
                field: "value",
            });
        }
    }
    for (row, region) in t.regions.iter().enumerate() {
        if let Some(code) = region.subject {
            references.push(Reference {
                code,
                owner: Owner::Subject(region.component),
                table: Table::Regions,
                row,
                field: "subject",
            });
        }
        if let Some(code) = region.key {
            references.push(Reference {
                code,
                owner: Owner::Key,
                table: Table::Regions,
                row,
                field: "key",
            });
        }
    }
    for (row, fill) in t.arm_props.iter().enumerate() {
        let ArmPropFill::Value(code) = fill.fill else {
            continue;
        };
        // The region's component, whose state the value reads; the flow
        // checks found the arm and its region.
        let region = t.arms.get(fill.arm.index()).and_then(|arm| t.regions.get(arm.region.index()));
        let (component, params) = match region {
            Some(region) if region.kind == RegionKind::For => (region.component, 2),
            Some(region) => (region.component, 0),
            None => return meter.fail(Table::ArmProps, row, "arm", Problem::OutOfRange),
        };
        references.push(Reference {
            code,
            owner: Owner::ArmProp(component, params),
            table: Table::ArmProps,
            row,
            field: "value",
        });
    }
    // A value handed ahead is an arm's value worked out when the child
    // calls: over the region's component and, in a `for`, the calling row's
    // item and index, as the arm's value props are.
    for (row, handed) in t.handed.iter().enumerate() {
        let region = t
            .arm_props
            .get(handed.fill.index())
            .and_then(|fill| t.arms.get(fill.arm.index()))
            .and_then(|arm| t.regions.get(arm.region.index()));
        let Some(region) = region else {
            return meter.fail(Table::Handed, row, "fill", Problem::OutOfRange);
        };
        let params = if region.kind == RegionKind::For { 2 } else { 0 };
        references.push(Reference {
            code: handed.body,
            owner: Owner::ArmProp(region.component, params),
            table: Table::Handed,
            row,
            field: "body",
        });
    }
    for (row, input) in t.inputs.iter().enumerate() {
        references.push(Reference {
            code: input.value,
            owner: Owner::Input(input.component),
            table: Table::Inputs,
            row,
            field: "value",
        });
    }
    for (row, argument) in t.event_arguments.iter().enumerate() {
        references.push(Reference {
            code: argument.body,
            owner: Owner::EventArgument(argument.event),
            table: Table::EventArguments,
            row,
            field: "body",
        });
    }
    for (row, exit) in t.exits.iter().enumerate() {
        references.push(Reference {
            code: exit.condition,
            owner: Owner::Condition,
            table: Table::Exits,
            row,
            field: "condition",
        });
    }
    for (row, entry) in t.entries.iter().enumerate() {
        if let Some(code) = entry.if_ {
            references.push(Reference {
                code,
                owner: Owner::Outside,
                table: Table::Entries,
                row,
                field: "if",
            });
        }
    }
    for (row, task) in t.tasks.iter().enumerate() {
        references.push(Reference {
            code: task.when,
            owner: Owner::Condition,
            table: Table::Tasks,
            row,
            field: "when",
        });
        if let Some(code) = task.key {
            references.push(Reference {
                code,
                owner: Owner::Condition,
                table: Table::Tasks,
                row,
                field: "key",
            });
        }
        if let Schedule::AfterMoment(code) = task.schedule {
            references.push(Reference {
                code,
                owner: Owner::Condition,
                table: Table::Tasks,
                row,
                field: "schedule",
            });
        }
        if let Some(code) = task.waits {
            references.push(Reference {
                code,
                owner: Owner::Condition,
                table: Table::Tasks,
                row,
                field: "waits",
            });
        }
    }
    for (row, read) in t.reads.iter().enumerate() {
        let id = ReadId(u32::try_from(row).unwrap_or(u32::MAX));
        references.push(Reference {
            code: read.arguments,
            owner: Owner::Worked(Among::Read(id)),
            table: Table::Reads,
            row,
            field: "arguments",
        });
        if let Some(code) = read.when {
            references.push(Reference {
                code,
                owner: Owner::Worked(Among::Read(id)),
                table: Table::Reads,
                row,
                field: "when",
            });
        }
    }
    Ok(references)
}

/// Each distinct body is checked once, however many rows share it, and the
/// distinct bodies must be disjoint, so the work is linear in the code pool.
/// What depends on the row (what it may read and store) is checked per
/// reference from the body's summary, at a cost bounded by the row's own
/// declared writes.
/// Every body checked against every row that runs it, over the one list of
/// bodies. Returns what the bodies hold (`Marks`).
fn check_bodies(t: &Tables, bodies: &[Reference], made: &Made, placed: &[bool], site_objects: &SiteObjects, meter: &mut Meter) -> LoadResult<Marks> {
    // Stable, so the first reference to a body is the first in row order.
    // The sort was charged with the list.
    let mut references: Vec<&Reference> = bodies.iter().collect();
    crate::compact_sort::sort_by_key(&mut references, |r| (r.code.start, r.code.len, r.code.locals));
    let holds = router_holds(t, meter)?;
    meter.charge(
        t.routes
            .len()
            .saturating_add(t.externs.len())
            .saturating_add(t.derives.len())
            .saturating_add(t.route_props.len())
            .saturating_add(t.stack_props.len())
            .saturating_add(t.bindings.len())
            .saturating_add(t.regions.len())
            .saturating_add(t.arm_props.len())
            .saturating_add(t.inputs.len())
            .saturating_add(t.slots.len()),
        Table::Code,
        0,
    )?;
    let saved = t
        .slots
        .iter()
        .enumerate()
        .filter(|(_, slot)| slot.saved)
        .map(|(row, _)| SlotId(row_number(row)))
        .collect();
    let persist = t
        .slots
        .iter()
        .enumerate()
        .filter(|(_, slot)| slot.persist)
        .map(|(row, _)| SlotId(row_number(row)))
        .collect();
    let mut marks = Marks {
        presents: vec![false; t.actions.len()],
        routes: vec![false; t.routes.len()],
        sends: vec![false; t.externs.len()],
        sent_into: Vec::new(),
        derive_reads: vec![Vec::new(); t.derives.len()],
        prop_reads: vec![Vec::new(); t.route_props.len()],
        stack_prop_reads: vec![Vec::new(); t.stack_props.len()],
        binding_reads: vec![Vec::new(); t.bindings.len()],
        ask_reads: vec![Vec::new(); t.reads.len()],
        subject_reads: vec![Vec::new(); t.regions.len()],
        arm_prop_reads: vec![Vec::new(); t.arm_props.len()],
        input_reads: vec![Vec::new(); t.inputs.len()],
        saved,
        persist,
        kept: kept_slots(t, meter)?,
        given_moments_work: 0,
    };
    let judged = Judged::new(t, meter)?;
    let mut current: Option<(Code, Summary)> = None;
    // The body and what it was last checked for as the router's code: a
    // body run by rows that want other values of it is checked again.
    let mut routed: Option<(Code, RouterCode)> = None;
    let mut end: u64 = 0;
    // In a server program, per action: its first `answer` and the mutations
    // it sends into, for `check_answers`.
    let server = t.header.kind == PlanKind::Server;
    let mut steps: Vec<(Option<usize>, Vec<MutationId>)> = Vec::new();
    if server {
        steps.resize_with(t.actions.len(), Default::default);
    }
    let mut condition_reads: Vec<(&Reference, Vec<Read>)> = Vec::new();
    for &reference in &references {
        let code = reference.code;
        let summary = match current {
            Some((known, ref summary)) if known == code => summary,
            _ => {
                if u64::from(code.start) < end {
                    return reference.fail(meter, None, Problem::Overlaps);
                }
                let summary = check_code(t, reference, &judged, meter, &mut marks)?;
                end = u64::from(code.start).saturating_add(u64::from(code.len));
                &current.insert((code, summary)).1
            }
        };
        if let Some(router) = router_code(t, reference, holds.as_ref()) {
            // Made from the rows that declare the body's values, and
            // compared with the last: each its size, for every row.
            meter.charge(router.size().saturating_mul(2), reference.table, reference.row)?;
            if routed.as_ref().is_none_or(|(known, checked)| *known != code || *checked != router) {
                let instrs = t.body(code).unwrap_or_default();
                if let Err((at, problem)) = check_router_code(t, instrs, &summary.depths, &router, holds.as_ref(), meter) {
                    return reference.fail(meter, Some(at), problem);
                }
                routed = Some((code, router));
            }
        }
        check_owner(t, reference, summary, made, placed, site_objects, meter)?;
        if matches!(reference.owner, Owner::Condition | Owner::Outside) {
            meter.charge(summary.read_set.len().saturating_add(1), reference.table, reference.row)?;
            condition_reads.push((reference, summary.read_set.clone()));
        }
        if let Owner::Action(action) = reference.owner {
            if let Some(presents) = marks.presents.get_mut(action.index()) {
                *presents =
                    summary.first_go.is_some() || summary.first_grow.is_some() || handed_store(t, reference, meter)?.is_some();
            }
            if let Some(step) = steps.get_mut(action.index()) {
                meter.charge(summary.sends_into.len(), reference.table, reference.row)?;
                *step = (summary.first_answer, summary.sends_into.clone());
            }
        }
        // What it reads is kept for the rows whose changes the step
        // follows: of every body of the row, merged (a read has two, its
        // arguments and its `when`; every other row one).
        let kept = match reference.owner {
            Owner::Worked(Among::Derive(derive)) => marks.derive_reads.get_mut(derive.index()),
            Owner::Worked(Among::Read(read)) => marks.ask_reads.get_mut(read.index()),
            Owner::RouteProp => marks.prop_reads.get_mut(reference.row),
            Owner::StackProp => marks.stack_prop_reads.get_mut(reference.row),
            Owner::Binding(_) => marks.binding_reads.get_mut(reference.row),
            Owner::Subject(_) => marks.subject_reads.get_mut(reference.row),
            // A value handed ahead is worked out when it is called, never
            // followed.
            Owner::ArmProp(..) if reference.table == Table::ArmProps => marks.arm_prop_reads.get_mut(reference.row),
            Owner::Input(_) => marks.input_reads.get_mut(reference.row),
            _ => None,
        };
        if let Some(kept) = kept {
            if kept.is_empty() {
                meter.charge(summary.read_set.len(), reference.table, reference.row)?;
                kept.clone_from(&summary.read_set);
            } else {
                let held = kept.len().saturating_add(summary.read_set.len());
                meter.charge(held.saturating_mul(2), reference.table, reference.row)?;
                merge_sorted_reads(kept, &summary.read_set);
            }
        }
    }
    // At most one pair per instruction, so sorting is charged as the code
    // walked once more for each halving.
    let pairs = marks.sent_into.len();
    let halvings = usize::BITS.saturating_sub(pairs.leading_zeros()) as usize;
    meter.charge(pairs.saturating_mul(halvings.saturating_add(1)), Table::Code, 0)?;
    crate::compact_sort::sort_unstable(&mut marks.sent_into);
    marks.sent_into.dedup();
    meter.charge(t.reads.len().saturating_add(t.derives.len()).saturating_add(t.tasks.len()), Table::Tasks, 0)?;
    let mut given_moments_work = u32::try_from(
        t.slots
            .len()
            .saturating_add(t.derives.len())
            .saturating_add(t.reads.len())
            .saturating_add(t.tasks.len()),
    )
    .unwrap_or(u32::MAX);
    for list in marks.ask_reads.iter().chain(&marks.derive_reads) {
        given_moments_work = given_moments_work.saturating_add(u32::try_from(list.len()).unwrap_or(u32::MAX));
    }
    for row in &t.tasks {
        for code in core::iter::once(row.when).chain(row.key) {
            given_moments_work = given_moments_work.saturating_add(code.len);
        }
    }
    marks.given_moments_work = given_moments_work;
    // Ephemeral presentation settlement (`e.presented`) is not saved in `Saved`
    // checkpoints and resets to `false` on `Record::load`. Fact derives
    // (`row.fact`), task/exit conditions (`Owner::Condition`), and outside
    // conditions (`Owner::Outside`) must not depend on `Read::EntryPresented`
    // directly or transitively so valid checkpoints always reload cleanly.
    let mut read_presented = vec![false; t.reads.len()];
    let mut derive_presented = vec![false; t.derives.len()];
    let mut read_idx = 0usize;
    for row in 0..=t.derives.len() {
        while t.reads.get(read_idx).is_some_and(|r| r.position as usize <= row) {
            let reads = marks.ask_reads.get(read_idx).map_or(&[][..], Vec::as_slice);
            meter.charge(reads.len().saturating_add(1), Table::Reads, read_idx)?;
            let uses = reads.iter().any(|r| match *r {
                Read::EntryPresented => true,
                Read::Derive(d) => derive_presented.get(d.index()).copied().unwrap_or(false),
                Read::Asked(r2) => read_presented.get(r2.index()).copied().unwrap_or(false),
                _ => false,
            });
            if let Some(slot) = read_presented.get_mut(read_idx) {
                *slot = uses;
            }
            read_idx = read_idx.saturating_add(1);
        }
        let Some(derive) = t.derives.get(row) else {
            break;
        };
        let reads = marks.derive_reads.get(row).map_or(&[][..], Vec::as_slice);
        meter.charge(reads.len().saturating_add(1), Table::Derives, row)?;
        let uses = reads.iter().any(|r| match *r {
            Read::EntryPresented => true,
            Read::Derive(d) => derive_presented.get(d.index()).copied().unwrap_or(false),
            Read::Asked(r2) => read_presented.get(r2.index()).copied().unwrap_or(false),
            _ => false,
        });
        if let Some(slot) = derive_presented.get_mut(row) {
            *slot = uses;
        }
        if derive.fact && uses {
            return meter.fail(Table::Derives, row, "body", Problem::ReadNotAllowed);
        }
    }
    for (reference, reads) in condition_reads {
        meter.charge(reads.len().saturating_add(1), reference.table, reference.row)?;
        let uses = reads.iter().any(|r| match *r {
            Read::EntryPresented => true,
            Read::Derive(d) => derive_presented.get(d.index()).copied().unwrap_or(false),
            Read::Asked(r2) => read_presented.get(r2.index()).copied().unwrap_or(false),
            _ => false,
        });
        if uses {
            return reference.fail(meter, None, Problem::ReadNotAllowed);
        }
    }
    if server {
        check_answers(t, &steps, meter)?;
    }
    Ok(marks)
}

/// Merges two already-sorted, deduplicated [`Read`] lists in strictly linear
/// time (`O(kept.len() + extra.len())`) so merged read-set work stays within
/// the loader's linear `2 * held` meter charge.
#[inline(never)]
fn merge_sorted_reads(kept: &mut Vec<Read>, extra: &[Read]) {
    if extra.is_empty() {
        return;
    }
    let mut out = Vec::with_capacity(kept.len().saturating_add(extra.len()));
    let (mut i, mut j) = (0usize, 0usize);
    while let (Some(&a), Some(&b)) = (kept.get(i), extra.get(j)) {
        match a.cmp(&b) {
            core::cmp::Ordering::Less => {
                out.push(a);
                i = i.saturating_add(1);
            }
            core::cmp::Ordering::Greater => {
                out.push(b);
                j = j.saturating_add(1);
            }
            core::cmp::Ordering::Equal => {
                out.push(a);
                i = i.saturating_add(1);
                j = j.saturating_add(1);
            }
        }
    }
    if let Some(rest) = kept.get(i..) {
        out.extend_from_slice(rest);
    }
    if let Some(rest) = extra.get(j..) {
        out.extend_from_slice(rest);
    }
    *kept = out;
}

/// In a server program, no action an entry with no answer type reaches
/// answers: nothing waits for that send's answer. A record goes from its
/// entry's action to each mutation's `then` the action sends into, and on;
/// a server program has no tasks, routes or handlers to reach others. So
/// the walk runs backward once from every action that answers, over those
/// edges, marking each action that reaches one with the answer it reaches;
/// then each entry looks at its action. Linear in actions and edges, all
/// charged.
fn check_answers(t: &Tables, steps: &[(Option<usize>, Vec<MutationId>)], meter: &mut Meter) -> LoadResult<()> {
    let edges: usize = steps.iter().map(|(_, sends)| sends.len().saturating_mul(2)).sum();
    meter.charge(steps.len().saturating_add(edges).saturating_mul(2), Table::Actions, 0)?;
    // Who sends into a mutation whose `then` or `else` is each action.
    let mut callers: Vec<Vec<usize>> = vec![Vec::new(); steps.len()];
    for (action, (_, sends)) in steps.iter().enumerate() {
        for handler in sends.iter().flat_map(|mutation| {
            t.mutation(*mutation)
                .into_iter()
                .flat_map(|m| m.then.into_iter().chain(m.else_action))
        }) {
            if let Some(list) = callers.get_mut(handler.index()) {
                list.push(action);
            }
        }
    }
    // The answer each action reaches: the action that answers and where.
    let mut reaches: Vec<Option<(usize, usize)>> = vec![None; steps.len()];
    let mut pending: Vec<(usize, (usize, usize))> = steps
        .iter()
        .enumerate()
        .filter_map(|(action, (answer, _))| answer.map(|at| (action, (action, at))))
        .collect();
    while let Some((action, witness)) = pending.pop() {
        let Some(mark) = reaches.get_mut(action) else {
            continue;
        };
        if mark.is_some() {
            continue;
        }
        *mark = Some(witness);
        for caller in callers.get(action).map_or(&[][..], Vec::as_slice) {
            pending.push((*caller, witness));
        }
    }
    for (row, entry) in t.entries.iter().enumerate() {
        meter.charge(1, Table::Entries, row)?;
        if entry.answers.is_none_or(|answers| answers.answer.is_some()) {
            continue;
        }
        if let Some(Some((action, at))) = reaches.get(entry.action.index()) {
            return meter.fail_at(Table::Actions, *action, "body", Some(*at), Problem::NoAnswerType);
        }
    }
    Ok(())
}

/// The checks of a body that do not depend on which row runs it, and what
/// the per-row checks need to know about it.
fn check_code(
    t: &Tables,
    reference: &Reference,
    judged: &Judged,
    meter: &mut Meter,
    marks: &mut Marks,
) -> LoadResult<Summary> {
    let code = reference.code;
    let Some(instrs) = t.body(code) else {
        return reference.fail(meter, None, Problem::OutOfRange);
    };
    // The depth and target maps.
    if !meter.take(instrs.len().saturating_mul(2)) {
        return reference.fail(meter, None, Problem::TooMuchWork);
    }
    if code.locals > MAX_LOCALS {
        return reference.fail(meter, None, Problem::TooLarge);
    }
    let mut checker = BodyChecker {
        t,
        instrs,
        locals: code.locals,
        depths: vec![None; instrs.len()],
        targeted: vec![false; instrs.len()],
        summary: Summary::default(),
        judged,
        meter,
        marks,
    };
    if let Err((at, problem)) = checker.block(0, instrs.len(), 0, Some(0)) {
        return reference.fail(checker.meter, Some(at), problem);
    }
    let mut summary = checker.summary;
    summary.depths = checker.depths;
    if !checker.meter.take(sort_work(summary.stores.len())) {
        return reference.fail(checker.meter, None, Problem::TooMuchWork);
    }
    crate::compact_sort::sort_unstable(&mut summary.stores);
    summary.stores.dedup_by_key(|(slot, _)| *slot);
    // Each instruction adds at most two reads, so this is linear in the body.
    let reads = summary.reads.len();
    if !checker.meter.take(sort_work(reads).saturating_add(reads)) {
        return reference.fail(checker.meter, None, Problem::TooMuchWork);
    }
    let mut read_set: Vec<Read> = summary.reads.iter().map(|(read, _)| *read).collect();
    crate::compact_sort::sort_unstable(&mut read_set);
    read_set.dedup();
    summary.read_set = read_set;
    Ok(summary)
}

/// In a plan with a router, what a body is checked for as the router's
/// code: the tags of its parameters and of the value it gives, from the
/// rows that declare them, and the component whose props and own slots it
/// reads. A value handed in by a host (an event's values) is plain. Its
/// work is in proportion to what it makes, which the caller charges
/// ([`RouterCode::size`]).
fn router_code(t: &Tables, reference: &Reference, holds: Option<&Holds>) -> Option<RouterCode> {
    let router = t.router?;
    let typed = |ty: TypeId| tag_of(t, holds, ty);
    let row = reference.row;
    let field = |fields: Option<&[FieldRow]>, at: usize| fields.and_then(|f| f.get(at)).and_then(|f| typed(f.ty));
    let position = |start: u32| row.saturating_sub(start as usize);
    let none = || Vec::new();
    let (params, returns, component) = match reference.owner {
        Owner::SlotStart => (none(), t.slots.get(row).and_then(|slot| typed(slot.ty)), None),
        Owner::Worked(Among::Derive(derive)) => (none(), t.derives.get(derive.index()).and_then(|d| typed(d.ty)), None),
        Owner::Worked(Among::Read(_)) | Owner::Condition | Owner::Outside => (none(), None, None),
        Owner::Action(action) => {
            let params = t.params(action).unwrap_or_default().iter().map(|f| typed(f.ty)).collect();
            (params, None, None)
        }
        Owner::Argument(handler) => {
            let start = t.handlers.get(handler.index()).map_or(0, |h| h.arguments.start);
            let component = t.handlers.get(handler.index()).map(|h| h.component);
            (none(), field(t.handler_params(handler), position(start)), component)
        }
        Owner::EventArgument(event) => {
            let start = t.engine_events.get(event.index()).map_or(0, |e| e.arguments.start);
            let component = t.engine_events.get(event.index()).map(|e| e.component);
            (none(), field(t.engine_event_params(event), position(start)), component)
        }
        Owner::OwnStart(component) => (none(), t.component_slots.get(row).and_then(|slot| typed(slot.ty)), Some(component)),
        Owner::ComponentAction(component, action) => {
            let params = t
                .component_actions
                .get(action.index())
                .and_then(|a| t.fields_of(a.params))
                .unwrap_or_default()
                .iter()
                .map(|f| typed(f.ty))
                .collect();
            (params, None, Some(component))
        }
        Owner::Binding(component) | Owner::Input(component) => (none(), None, Some(component)),
        Owner::Subject(component) => {
            let region = t.regions.get(row);
            let listed = region
                .filter(|region| region.kind == RegionKind::For)
                .and_then(|region| region.item)
                .and_then(typed)
                .map(|item| Tag::List(Box::new(item)));
            (none(), listed, Some(component))
        }
        Owner::Key => {
            let item = t.regions.get(row).and_then(|region| region.item).and_then(typed);
            (vec![item], None, None)
        }
        Owner::RouteProp => (none(), None, None),
        Owner::StackProp => {
            let fill = t.stack_props.get(row);
            let route = fill.and_then(|fill| t.stack_routes.get(fill.route.index()));
            let returns = route.and_then(|route| {
                let prop = t.props_of(route.component)?.get(position(route.props.start))?;
                match prop.ty {
                    PropType::Value(ty) => typed(ty),
                    PropType::Action(_) => None,
                }
            });
            let entry = holds.map(|_| Tag::Entry);
            (vec![entry], returns, None)
        }
        Owner::ArmProp(component, count) => {
            // The arm and its region: of the value's own row, or of the
            // fill a value handed ahead belongs to.
            let (fill_row, handed) = match reference.table {
                Table::Handed => (t.handed.get(row).map(|h| h.fill.index()), true),
                _ => (Some(row), false),
            };
            let fill = fill_row.and_then(|f| t.arm_props.get(f));
            let arm = fill.and_then(|fill| t.arms.get(fill.arm.index()));
            let region = arm.and_then(|arm| t.regions.get(arm.region.index()));
            let returns = match (arm, fill) {
                (Some(_), Some(fill)) if handed => match fill.fill {
                    ArmPropFill::Action { does, values } => field(t.does_params(component, does), position(values.start)),
                    ArmPropFill::Value(_) => None,
                },
                (Some(arm), Some(_)) => match arm.shows {
                    Shows::Component { component: child, props } => {
                        let at = fill_row.unwrap_or(0).saturating_sub(props.start as usize);
                        t.props_of(child).and_then(|props| props.get(at)).and_then(|prop| match prop.ty {
                            PropType::Value(ty) => typed(ty),
                            PropType::Action(_) => None,
                        })
                    }
                    Shows::Object(_) => None,
                },
                _ => None,
            };
            let params = if count > 0 {
                vec![region.and_then(|region| region.item).and_then(typed), None]
            } else {
                none()
            };
            (params, returns, Some(component))
        }
    };
    Some(RouterCode {
        start: matches!(reference.owner, Owner::SlotStart) && row == router.slot.index(),
        slot: router.slot,
        params,
        returns,
        component,
    })
}

/// In a plan with a router, where a root action stores a handed router in
/// the router's slot ([`stores_handed`]), which can grow the stack as a
/// `push` can. Charged the body's length.
fn handed_store(t: &Tables, reference: &Reference, meter: &mut Meter) -> LoadResult<Option<usize>> {
    let Owner::Action(action) = reference.owner else {
        return Ok(None);
    };
    if t.router.is_none() {
        return Ok(None);
    }
    let instrs = t.body(reference.code).unwrap_or_default();
    meter.charge(instrs.len(), reference.table, reference.row)?;
    Ok(stores_handed(t, action, instrs))
}

impl Summary {
    /// A read's answer or status read at `pc`.
    fn later_read(&mut self, read: ReadId, pc: usize) {
        if self.latest_read.is_none_or(|(latest, _)| read > latest) {
            self.latest_read = Some((read, pc));
        }
    }
}

/// What a body reads and stores, each with the offset of an instruction
/// that does it.
#[derive(Default)]
struct Summary {
    /// The first read of a slot or a derive.
    first_state_read: Option<usize>,
    /// The first read of `now` or of what is known.
    first_known_read: Option<usize>,
    /// The derive with the largest row number read, at its first read.
    latest_derive: Option<(DeriveId, usize)>,
    /// The read with the largest row number whose answer or status is
    /// read, at its first read.
    latest_read: Option<(ReadId, usize)>,
    first_param: Option<usize>,
    /// The largest parameter index read, at its first read.
    widest_param: Option<(u16, usize)>,
    first_store: Option<usize>,
    first_request: Option<usize>,
    /// The first request only a client can carry out: a `go`, or a send of a
    /// `client` declaration.
    first_client: Option<usize>,
    /// The first `go`.
    first_go: Option<usize>,
    /// The first router function that can leave the router with an entry
    /// it did not have: `push`, `replace` or `go`.
    first_grow: Option<usize>,
    /// The first `back` or `dismiss`.
    first_leave: Option<usize>,
    /// The first `exit`.
    first_exit: Option<usize>,
    /// The first `answer`.
    first_answer: Option<usize>,
    /// Each mutation a `send into` sends into, in body order: where a
    /// server program's record goes next, through the mutation's `then`.
    sends_into: Vec<MutationId>,
    /// The first send into a mutation whose `then` needs a client.
    first_then_client: Option<usize>,
    /// Each slot stored, at its first store; sorted and distinct once the
    /// body is checked.
    stores: Vec<(SlotId, usize)>,
    /// The first read of a component's own slot or prop.
    first_view_read: Option<usize>,
    /// The first read of the environment.
    first_env_read: Option<usize>,
    /// The first store of a component's own slot.
    first_own_store: Option<usize>,
    /// The first call of an action prop.
    first_prop_call: Option<usize>,
    /// The first trigger fired.
    first_fire: Option<usize>,
    /// The first haptic instruction.
    first_haptic: Option<usize>,
    /// Each trigger's object, at the instruction firing it.
    fires: Vec<(ObjectId, usize)>,
    /// Every read that can change between steps, at the instruction making
    /// it, in body order.
    reads: Vec<(Read, usize)>,
    /// The same reads, sorted and distinct, once the body is checked.
    read_set: Vec<Read>,
    /// Each own slot stored and each action prop called, by position, at
    /// the instruction doing it.
    own_stores: Vec<(u16, usize)>,
    prop_calls: Vec<(u16, usize)>,
    /// The stack depth on entry to each instruction a path reaches, for
    /// the router's check.
    depths: Vec<Option<usize>>,
}

/// Where a read is worked out in a pass over the derives (checked in
/// range with the reads' rows; one out of range reads as after every
/// derive).
fn position(t: &Tables, read: ReadId) -> u32 {
    t.reads.get(read.index()).map_or(u32::MAX, |row| row.position)
}

/// What this row may read and store, against its body's summary. The
/// earliest offending instruction is named.
fn check_owner(t: &Tables, reference: &Reference, s: &Summary, made: &Made, placed: &[bool], site_objects: &SiteObjects, meter: &mut Meter) -> LoadResult<()> {
    if !meter.take(1) {
        return reference.fail(meter, None, Problem::TooMuchWork);
    }
    let earliest = |found: &[(Option<usize>, Problem)]| {
        found
            .iter()
            .filter_map(|(at, problem)| at.map(|at| (at, *problem)))
            .min_by_key(|(at, _)| *at)
    };
    // Only a component's code reads, stores or calls through the view.
    let root = [
        (s.first_view_read, Problem::ReadNotAllowed),
        (s.first_own_store, Problem::StoreNotAllowed),
        (s.first_prop_call, Problem::RequestNotAllowed),
        (s.first_fire, Problem::RequestNotAllowed),
    ];
    let with_root = |found: &[(Option<usize>, Problem)]| {
        let mut all: Vec<(Option<usize>, Problem)> = found.to_vec();
        all.extend(root);
        earliest(&all)
    };
    let found = match reference.owner {
        Owner::SlotStart => with_root(&[
            (s.first_state_read, Problem::ReadNotAllowed),
            (s.first_known_read, Problem::ReadNotAllowed),
            (s.first_param, Problem::ReadNotAllowed),
            (s.first_store, Problem::StoreNotAllowed),
            (s.first_request, Problem::RequestNotAllowed),
            (s.first_haptic, Problem::RequestNotAllowed),
        ]),
        // The derive and the read read last are the last worked out of
        // what it reads: the derives' rows and the reads' positions never
        // fall.
        Owner::Worked(this) => with_root(&[
            (s.first_param, Problem::ReadNotAllowed),
            (s.first_store, Problem::StoreNotAllowed),
            (s.first_request, Problem::RequestNotAllowed),
            (s.first_haptic, Problem::RequestNotAllowed),
            (
                s.latest_derive.filter(|(derive, _)| !Among::Derive(*derive).before(this, t)).map(|(_, at)| at),
                Problem::ReadsLaterDerive,
            ),
            (
                s.latest_read.filter(|(read, _)| !Among::Read(*read).before(this, t)).map(|(_, at)| at),
                Problem::ReadsLaterRead,
            ),
        ]),
        Owner::Argument(handler) => {
            let values = t.event_values(handler).map_or(0, <[_]>::len);
            let wide = s.widest_param.filter(|(index, _)| *index as usize >= values).map(|(_, at)| at);
            let component = t.handlers.get(handler.index()).map(|row| row.component);
            let view = component.and_then(|component| view_problem(t, component, s, made, placed, site_objects, meter));
            earliest(&[
                (wide, Problem::OutOfRange),
                (view.map(|(at, _)| at), view.map_or(Problem::OutOfRange, |(_, problem)| problem)),
                (s.first_state_read, Problem::ReadNotAllowed),
                (s.first_known_read, Problem::ReadNotAllowed),
                (s.first_store, Problem::StoreNotAllowed),
                (s.first_own_store, Problem::StoreNotAllowed),
                (s.first_request, Problem::RequestNotAllowed),
                (s.first_prop_call, Problem::RequestNotAllowed),
                (s.first_fire, Problem::RequestNotAllowed),
                (s.first_haptic, Problem::RequestNotAllowed),
            ])
        }
        Owner::EventArgument(event) => {
            let values = t.engine_event_values(event).map_or(0, <[_]>::len);
            let wide = s.widest_param.filter(|(index, _)| *index as usize >= values).map(|(_, at)| at);
            let component = t.engine_events.get(event.index()).map(|row| row.component);
            let view = component.and_then(|component| view_problem(t, component, s, made, placed, site_objects, meter));
            earliest(&[
                (wide, Problem::OutOfRange),
                (view.map(|(at, _)| at), view.map_or(Problem::OutOfRange, |(_, problem)| problem)),
                (s.first_state_read, Problem::ReadNotAllowed),
                (s.first_known_read, Problem::ReadNotAllowed),
                (s.first_store, Problem::StoreNotAllowed),
                (s.first_own_store, Problem::StoreNotAllowed),
                (s.first_request, Problem::RequestNotAllowed),
                (s.first_prop_call, Problem::RequestNotAllowed),
                (s.first_fire, Problem::RequestNotAllowed),
                (s.first_haptic, Problem::RequestNotAllowed),
            ])
        }
        Owner::Key => with_root(&[
            (s.widest_param.filter(|(index, _)| *index > 0).map(|(_, at)| at), Problem::OutOfRange),
            (s.first_state_read, Problem::ReadNotAllowed),
            (s.first_known_read, Problem::ReadNotAllowed),
            (s.first_store, Problem::StoreNotAllowed),
            (s.first_request, Problem::RequestNotAllowed),
            (s.first_haptic, Problem::RequestNotAllowed),
        ]),
        Owner::ArmProp(component, params) => {
            let view = view_problem(t, component, s, made, placed, site_objects, meter);
            let wide = s.widest_param.filter(|(index, _)| *index as usize >= params).map(|(_, at)| at);
            earliest(&[
                (wide, Problem::ReadNotAllowed),
                (view.map(|(at, _)| at), view.map_or(Problem::OutOfRange, |(_, problem)| problem)),
                (s.first_state_read, Problem::ReadNotAllowed),
                (s.first_known_read, Problem::ReadNotAllowed),
                (s.first_store, Problem::StoreNotAllowed),
                (s.first_own_store, Problem::StoreNotAllowed),
                (s.first_request, Problem::RequestNotAllowed),
                (s.first_prop_call, Problem::RequestNotAllowed),
                (s.first_fire, Problem::RequestNotAllowed),
                (s.first_haptic, Problem::RequestNotAllowed),
            ])
        }
        Owner::OwnStart(component)
        | Owner::Binding(component)
        | Owner::Subject(component)
        | Owner::Input(component) => {
            let view = view_problem(t, component, s, made, placed, site_objects, meter);
            // A slot's start reads only props: there are no slots yet.
            let own = match reference.owner {
                Owner::OwnStart(_) => s.reads.iter().find(|(read, _)| matches!(read, Read::Own(_))).map(|(_, at)| *at),
                _ => None,
            };
            earliest(&[
                (view.map(|(at, _)| at), view.map_or(Problem::OutOfRange, |(_, problem)| problem)),
                (own, Problem::ReadNotAllowed),
                (s.first_state_read, Problem::ReadNotAllowed),
                (s.first_known_read, Problem::ReadNotAllowed),
                (s.first_param, Problem::ReadNotAllowed),
                (s.first_store, Problem::StoreNotAllowed),
                (s.first_own_store, Problem::StoreNotAllowed),
                (s.first_request, Problem::RequestNotAllowed),
                (s.first_prop_call, Problem::RequestNotAllowed),
                (s.first_fire, Problem::RequestNotAllowed),
                (s.first_haptic, Problem::RequestNotAllowed),
            ])
        }
        Owner::ComponentAction(component, action) => {
            let params = t
                .component_actions
                .get(action.index())
                .and_then(|row| t.fields_of(row.params))
                .map_or(0, <[_]>::len);
            let wide = s.widest_param.filter(|(index, _)| *index as usize >= params).map(|(_, at)| at);
            let view = view_problem(t, component, s, made, placed, site_objects, meter);
            earliest(&[
                (wide, Problem::OutOfRange),
                (view.map(|(at, _)| at), view.map_or(Problem::OutOfRange, |(_, problem)| problem)),
                (s.first_state_read, Problem::ReadNotAllowed),
                (s.first_known_read, Problem::ReadNotAllowed),
                (s.first_store, Problem::StoreNotAllowed),
                (s.first_request, Problem::RequestNotAllowed),
            ])
        }
        Owner::StackProp => with_root(&[
            (s.widest_param.filter(|(index, _)| *index > 0).map(|(_, at)| at), Problem::ReadNotAllowed),
            (s.first_store, Problem::StoreNotAllowed),
            (s.first_request, Problem::RequestNotAllowed),
            (s.first_haptic, Problem::RequestNotAllowed),
        ]),
        Owner::RouteProp => with_root(&[
            (s.first_param, Problem::ReadNotAllowed),
            (s.first_store, Problem::StoreNotAllowed),
            (s.first_request, Problem::RequestNotAllowed),
            (s.first_haptic, Problem::RequestNotAllowed),
        ]),
        Owner::Condition => with_root(&[
            (s.first_param, Problem::ReadNotAllowed),
            (s.first_store, Problem::StoreNotAllowed),
            (s.first_request, Problem::RequestNotAllowed),
            (s.first_haptic, Problem::RequestNotAllowed),
        ]),
        Owner::Outside => {
            let client = client_read_by_server(t, reference, s, meter)?;
            with_root(&[
                (s.first_state_read, Problem::ReadNotAllowed),
                (s.first_param, Problem::ReadNotAllowed),
                (s.first_store, Problem::StoreNotAllowed),
                (s.first_request, Problem::RequestNotAllowed),
                (s.first_haptic, Problem::RequestNotAllowed),
                (client, Problem::ServerReadsClient),
            ])
        }
        Owner::Action(action) => {
            let params = t.params(action).map_or(0, <[_]>::len);
            let wide = s.widest_param.filter(|(index, _)| *index as usize >= params).map(|(_, at)| at);
            // The stores are distinct: if there are more than the declared
            // writes, one of the first that many plus one is undeclared, so
            // this looks at no more stores than the row declares, plus one.
            let declared = t.writes_of(action).map_or(0, <[_]>::len);
            let looked = s.stores.len().min(declared.saturating_add(1));
            // Each store looked at is one binary search of the writes.
            let search = (usize::BITS.saturating_sub(declared.leading_zeros()) as usize).saturating_add(1);
            if !meter.take(looked.saturating_mul(search)) {
                return reference.fail(meter, None, Problem::TooMuchWork);
            }
            let undeclared = s
                .stores
                .iter()
                .take(declared.saturating_add(1))
                .filter(|(slot, _)| t.write_position(action, *slot).is_none())
                .map(|(_, at)| *at)
                .min();
            // Only a client presents or sends to a `client` declaration, so an
            // action that does either must be marked to need one.
            let needs_client = t.actions.get(action.index()).is_some_and(ActionRow::needs_client);
            // A `push`, `replace` or `go` anywhere in the body, stored or
            // not, or a store of a handed router can grow the stack, which
            // shows a page: it needs a client too. The rule is about
            // showing a page. The commit's write of the router's next id,
            // when it keeps an entry of a `push` no action stored, shows
            // nothing, so the machine makes it on any side.
            let grows = match (s.first_grow, handed_store(t, reference, meter)?) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let client = match (s.first_client, grows) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let homeless = client.filter(|_| !needs_client);
            // An action that can run on the server may send there, and the
            // answer could not run a `then` that needs a client.
            let stranded = s.first_then_client.filter(|_| !needs_client);
            // A call's record never presents and never exits: it ends when
            // it answers, fails or is done. Only it answers.
            let server = t.header.kind == PlanKind::Server;
            let on_server = |at: Option<usize>| at.filter(|_| server);
            with_root(&[
                (wide, Problem::OutOfRange),
                (undeclared, Problem::StoreNotInWrites),
                (homeless, Problem::HomeNeedsClient),
                (stranded, Problem::AnswerNeedsClient),
                (on_server(s.first_go), Problem::NotOnServer),
                (on_server(grows), Problem::NotOnServer),
                (on_server(s.first_leave), Problem::NotOnServer),
                (on_server(s.first_exit), Problem::NotOnServer),
                (on_server(s.first_haptic), Problem::NotOnServer),
                (s.first_answer.filter(|_| !server), Problem::ServerOnly),
            ])
        }
    };
    // Component view bodies and component actions may read the client
    // environment (light/dark, text size, safe areas, viewport width/height,
    // locale, platform). Root bodies and own slot starts do not read the
    // environment.
    let env = s.first_env_read.filter(|_| {
        !matches!(
            reference.owner,
            Owner::Binding(_)
                | Owner::Subject(_)
                | Owner::ArmProp(_, _)
                | Owner::Input(_)
                | Owner::Argument(_)
                | Owner::EventArgument(_)
                | Owner::ComponentAction(_, _)
        )
    });
    let found = match (found, env) {
        (Some((at, _)), Some(env)) if env < at => Some((env, Problem::ReadNotAllowed)),
        (None, Some(env)) => Some((env, Problem::ReadNotAllowed)),
        (found, _) => found,
    };
    match found {
        Some((at, problem)) => reference.fail(meter, Some(at), problem),
        None => Ok(()),
    }
}

/// In the `if` of an entry the server starts, the first read of a resource a
/// client hands in: the server reads that `if` and is never told it. An
/// `if` reads no derive (`ReadNotAllowed`): what it works out is written
/// in place, so its own reads are all it reads. Looks at each read once,
/// charged.
fn client_read_by_server(t: &Tables, reference: &Reference, s: &Summary, meter: &mut Meter) -> LoadResult<Option<usize>> {
    let server = reference.table == Table::Entries && t.entries.get(reference.row).is_some_and(|entry| entry.starts == Place::Server);
    if !server {
        return Ok(None);
    }
    if !meter.take(s.reads.len()) {
        return reference.fail(meter, None, Problem::TooMuchWork);
    }
    let client = |read: &Read| match read {
        Read::Resource(resource) => t.resources.get(resource.index()).is_some_and(|row| row.from == Place::Client),
        _ => false,
    };
    Ok(s.reads.iter().find(|(read, _)| client(read)).map(|(_, at)| *at))
}

/// The first read, store or call through the view that `component` does not
/// have: an own slot past its slots, a prop past its props, a read of an
/// action prop or a call of a value prop. Looks at each once, charged.
fn view_problem(t: &Tables, component: ComponentId, s: &Summary, made: &Made, placed: &[bool], site_objects: &SiteObjects, meter: &mut Meter) -> Option<(usize, Problem)> {
    let props = t.props_of(component).unwrap_or(&[]);
    let slots = t.component_slots_of(component).map_or(0, <[_]>::len);
    let objects = t.components.get(component.index()).map_or(0, |row| row.objects);
    let is_placed = placed.get(component.index()).copied().unwrap_or(false);
    let fire_cost = (if is_placed { made.steps().saturating_add(1) } else { 1 }).saturating_add(site_objects.steps());
    let looked = s
        .reads
        .len()
        .saturating_add(s.own_stores.len())
        .saturating_add(s.prop_calls.len())
        .saturating_add(s.fires.len().saturating_mul(fire_cost));
    if !meter.take(looked) {
        return Some((0, Problem::TooMuchWork));
    }
    let prop = |position: u16, action: bool| match props.get(position as usize).map(|row| row.ty) {
        Some(PropType::Action(_)) if action => None,
        Some(PropType::Value(_)) if !action => None,
        Some(_) => Some(Problem::WrongKind),
        None => Some(Problem::OutOfRange),
    };
    let reads = s.reads.iter().filter_map(|(read, at)| match read {
        Read::Own(position) if *position as usize >= slots => Some((*at, Problem::OutOfRange)),
        Read::Prop(position) => prop(*position, false).map(|problem| (*at, problem)),
        _ => None,
    });
    let stores = s
        .own_stores
        .iter()
        .filter(|(position, _)| *position as usize >= slots)
        .map(|(_, at)| (*at, Problem::OutOfRange));
    let calls = s
        .prop_calls
        .iter()
        .filter_map(|(position, at)| prop(*position, true).map(|problem| (*at, problem)));
    let fires = s.fires.iter().filter_map(|(object, at)| {
        if object.0 >= objects {
            Some((*at, Problem::OutOfRange))
        } else if (is_placed && *object != ObjectId(0) && made.element_of(component, *object).is_none()) || site_objects.contains(component, *object) {
            Some((*at, Problem::WrongKind))
        } else {
            None
        }
    });
    reads.chain(stores).chain(calls).chain(fires).min_by_key(|(at, _)| *at)
}

type BodyResult = Result<(), (usize, Problem)>;

struct BodyChecker<'a> {
    t: &'a Tables,
    instrs: &'a [Instr],
    locals: u16,
    /// The stack depth on entry to each instruction, once a path reaches it.
    depths: Vec<Option<usize>>,
    /// Whether a jump targets each instruction.
    targeted: Vec<bool>,
    summary: Summary,
    /// What a `Valid` or a `Problem` may name.
    judged: &'a Judged,
    meter: &'a mut Meter,
    /// What the bodies hold, across every body.
    marks: &'a mut Marks,
}

impl BodyChecker<'_> {
    /// Check the block `lo..hi`: the whole body at nesting 0, or one region.
    /// `floor` is the stack depth on entry, `None` when no path reaches it.
    /// Recursion is bounded by [`MAX_NESTING`], checked before each descent.
    fn block(&mut self, lo: usize, hi: usize, nesting: u32, floor: Option<usize>) -> BodyResult {
        let region = nesting > 0;
        let last = hi.checked_sub(1).filter(|last| *last >= lo).ok_or((lo, Problem::NoReturn))?;
        let ends_right = match self.instrs.get(last) {
            Some(Instr::Return) => !region,
            Some(Instr::EndRegion) => region,
            _ => false,
        };
        if !ends_right {
            return Err((last, Problem::NoReturn));
        }
        if let Some(slot) = self.depths.get_mut(lo) {
            *slot = floor;
        }
        let mut pc = lo;
        while pc < hi {
            if !self.meter.take(1) {
                return Err((pc, Problem::TooMuchWork));
            }
            let instr = *self.instrs.get(pc).ok_or((pc, Problem::OutOfRange))?;
            if region && instr.is_request() {
                return Err((pc, Problem::RequestNotAllowed));
            }
            self.operands(instr, pc)?;
            let depth = self.depths.get(pc).copied().flatten();
            let next = pc.checked_add(1).ok_or((pc, Problem::OutOfRange))?;
            match instr {
                Instr::Return | Instr::EndRegion => {
                    if matches!(instr, Instr::Return) == region {
                        return Err((pc, Problem::MisplacedEnd));
                    }
                    if let (Some(depth), Some(floor)) = (depth, floor) {
                        if depth != floor.saturating_add(1) {
                            return Err((pc, Problem::StackMismatch));
                        }
                    }
                    pc = next;
                }
                Instr::Jump(target) | Instr::JumpIfFalse(target) | Instr::JumpIfNone(target) => {
                    let target = target as usize;
                    if target <= pc {
                        return Err((pc, Problem::BackwardJump));
                    }
                    if target >= hi {
                        return Err((pc, Problem::JumpOutside));
                    }
                    if let Some(mark) = self.targeted.get_mut(target) {
                        *mark = true;
                    }
                    let after = self.effect(instr, pc, depth, floor)?;
                    let jumped = match instr {
                        Instr::JumpIfNone(_) => after.and_then(|d| d.checked_sub(1)),
                        _ => after,
                    };
                    self.reach(target, jumped, pc)?;
                    if !matches!(instr, Instr::Jump(_)) {
                        self.reach(next, after, pc)?;
                    }
                    pc = next;
                }
                Instr::Map { item, len } | Instr::Filter { item, len } => {
                    if item >= self.locals {
                        return Err((pc, Problem::OutOfRange));
                    }
                    let region_end = next.checked_add(len as usize).ok_or((pc, Problem::RegionOutside))?;
                    if len == 0 || region_end >= hi {
                        return Err((pc, Problem::RegionOutside));
                    }
                    let inner = nesting.saturating_add(1);
                    if inner > MAX_NESTING {
                        return Err((pc, Problem::TooDeep));
                    }
                    if !self.meter.take(len as usize) {
                        return Err((pc, Problem::TooMuchWork));
                    }
                    let interior = self.targeted.get(next..region_end).unwrap_or(&[]);
                    if interior.iter().any(|t| *t) {
                        return Err((pc, Problem::JumpIntoRegion));
                    }
                    // The list is popped before the region runs.
                    let region_floor = match (depth, floor) {
                        (Some(depth), Some(floor)) => {
                            if depth < floor.saturating_add(1) {
                                return Err((pc, Problem::StackUnderflow));
                            }
                            depth.checked_sub(1)
                        }
                        _ => None,
                    };
                    self.block(next, region_end, inner, region_floor)?;
                    // A region lands on the instruction after it, as the
                    // list it builds replaces the list it read.
                    self.reach(region_end, depth, pc)?;
                    pc = region_end;
                }
                _ => {
                    let after = self.effect(instr, pc, depth, floor)?;
                    self.reach(next, after, pc)?;
                    pc = next;
                }
            }
        }
        Ok(())
    }

    /// The stack depth after `instr` falls through, checking underflow
    /// against the block's floor and the fixed stack limit.
    fn effect(&self, instr: Instr, pc: usize, depth: Option<usize>, floor: Option<usize>) -> Result<Option<usize>, (usize, Problem)> {
        let (Some(depth), Some(floor)) = (depth, floor) else {
            return Ok(None);
        };
        let (pops, pushes) = instr.stack_effect().ok_or((pc, Problem::UnknownFunction))?;
        let available = depth.saturating_sub(floor);
        if (pops as usize) > available {
            return Err((pc, Problem::StackUnderflow));
        }
        let after = depth.saturating_sub(pops as usize).saturating_add(pushes as usize);
        if after > MAX_STACK {
            return Err((pc, Problem::StackTooDeep));
        }
        Ok(Some(after))
    }

    /// Record that a path reaches `target` with `depth`; refuse a second path
    /// with another depth.
    fn reach(&mut self, target: usize, depth: Option<usize>, from: usize) -> BodyResult {
        let Some(depth) = depth else {
            return Ok(());
        };
        match self.depths.get_mut(target) {
            Some(slot @ None) => {
                *slot = Some(depth);
                Ok(())
            }
            Some(Some(known)) if *known == depth => Ok(()),
            Some(Some(_)) => Err((from, Problem::StackMismatch)),
            None => Err((from, Problem::JumpOutside)),
        }
    }

    /// Every operand of one instruction resolves. What the row running the
    /// body may read and store goes in the summary, checked per row.
    fn operands(&mut self, instr: Instr, pc: usize) -> BodyResult {
        let t = self.t;
        let fail = |problem| Err((pc, problem));
        let s = &mut self.summary;
        match instr {
            Instr::Number(value) if !value.is_finite() => fail(Problem::NotFinite),
            Instr::Text(id) if t.string(id).is_none() => fail(Problem::OutOfRange),
            Instr::Const(id) if id.index() >= t.data.len() => fail(Problem::OutOfRange),
            Instr::Slot(slot) => {
                if slot.index() >= t.slots.len() {
                    return fail(Problem::OutOfRange);
                }
                s.first_state_read.get_or_insert(pc);
                s.reads.push((Read::Slot(slot), pc));
                Ok(())
            }
            Instr::Own(position) | Instr::Prop(position) => {
                s.first_view_read.get_or_insert(pc);
                let read = if matches!(instr, Instr::Own(_)) { Read::Own(position) } else { Read::Prop(position) };
                s.reads.push((read, pc));
                Ok(())
            }
            Instr::StoreOwn(position) => {
                s.first_own_store.get_or_insert(pc);
                s.own_stores.push((position, pc));
                Ok(())
            }
            Instr::CallProp(position) => {
                s.first_prop_call.get_or_insert(pc);
                s.prop_calls.push((position, pc));
                Ok(())
            }
            Instr::Fire { object, trigger } => {
                if t.string(trigger).is_none() {
                    return fail(Problem::OutOfRange);
                }
                s.first_fire.get_or_insert(pc);
                s.fires.push((object, pc));
                Ok(())
            }
            Instr::Haptic { .. } => {
                s.first_haptic.get_or_insert(pc);
                s.first_client.get_or_insert(pc);
                Ok(())
            }
            Instr::SendInto { ext, mutation } => {
                let (Some(row), Some(target)) = (t.externs.get(ext.index()), t.mutation(mutation)) else {
                    return fail(Problem::OutOfRange);
                };
                // A server program has no reads: there a step asks a
                // source into a mutation, as it calls a send.
                if row.source && t.header.kind != PlanKind::Server {
                    return fail(Problem::SourceSent);
                }
                if t.sent_answer(ext, mutation).is_none() {
                    return fail(Problem::AnswerMismatch);
                }
                s.first_request.get_or_insert(pc);
                if row.place == Place::Client {
                    s.first_client.get_or_insert(pc);
                }
                // Its answer or failure runs the mutation's `then` or `else`
                // where the send was made.
                let needs_client = |action: ActionId| t.actions.get(action.index()).is_some_and(ActionRow::needs_client);
                if target.then.is_some_and(needs_client) || target.else_action.is_some_and(needs_client) {
                    s.first_then_client.get_or_insert(pc);
                }
                self.marks.sent_into.push((ext, mutation));
                s.sends_into.push(mutation);
                Ok(())
            }
            Instr::ClearMutation(mutation) => {
                if mutation.index() >= t.mutations.len() {
                    return fail(Problem::OutOfRange);
                }
                s.first_request.get_or_insert(pc);
                Ok(())
            }
            Instr::Refresh(read) => {
                if read.index() >= t.reads.len() {
                    return fail(Problem::OutOfRange);
                }
                s.first_request.get_or_insert(pc);
                Ok(())
            }
            Instr::ReadValue(read) | Instr::ReadPending(read) | Instr::ReadFailed(read) | Instr::ReadCurrent(read) => {
                if read.index() >= t.reads.len() {
                    return fail(Problem::OutOfRange);
                }
                s.first_state_read.get_or_insert(pc);
                s.reads.push((Read::Asked(read), pc));
                s.later_read(read, pc);
                Ok(())
            }
            Instr::ReadFailure { read, ty } => {
                if read.index() >= t.reads.len() || ty.index() >= t.types.len() {
                    return fail(Problem::OutOfRange);
                }
                if !t.is_failure(ty) {
                    return fail(Problem::WrongKind);
                }
                s.first_state_read.get_or_insert(pc);
                s.reads.push((Read::Asked(read), pc));
                s.later_read(read, pc);
                Ok(())
            }
            Instr::Mutation(mutation) | Instr::MutationPending(mutation) | Instr::MutationFailed(mutation) => {
                if mutation.index() >= t.mutations.len() {
                    return fail(Problem::OutOfRange);
                }
                s.first_state_read.get_or_insert(pc);
                s.reads.push((Read::Mutation(mutation), pc));
                Ok(())
            }
            Instr::MutationFailure { mutation, ty } => {
                if mutation.index() >= t.mutations.len() || ty.index() >= t.types.len() {
                    return fail(Problem::OutOfRange);
                }
                if !t.is_failure(ty) {
                    return fail(Problem::WrongKind);
                }
                s.first_state_read.get_or_insert(pc);
                s.reads.push((Read::Mutation(mutation), pc));
                Ok(())
            }
            Instr::Send(ext) => {
                let Some(row) = t.externs.get(ext.index()) else {
                    return fail(Problem::OutOfRange);
                };
                // Only a declaration with no answer type is told.
                if row.source {
                    return fail(Problem::SourceSent);
                }
                if row.answer.is_some() {
                    return fail(Problem::WrongKind);
                }
                if let Some(mark) = self.marks.sends.get_mut(ext.index()) {
                    *mark = true;
                }
                s.first_request.get_or_insert(pc);
                if row.place == Place::Client {
                    s.first_client.get_or_insert(pc);
                }
                Ok(())
            }
            Instr::Derive(derive) => {
                if derive.index() >= t.derives.len() {
                    return fail(Problem::OutOfRange);
                }
                s.first_state_read.get_or_insert(pc);
                s.reads.push((Read::Derive(derive), pc));
                if s.latest_derive.is_none_or(|(latest, _)| derive > latest) {
                    s.latest_derive = Some((derive, pc));
                }
                Ok(())
            }
            Instr::Param(index) => {
                s.first_param.get_or_insert(pc);
                if s.widest_param.is_none_or(|(widest, _)| index > widest) {
                    s.widest_param = Some((index, pc));
                }
                Ok(())
            }
            Instr::Local(index) | Instr::SetLocal(index) if index >= self.locals => {
                fail(Problem::OutOfRange)
            }
            Instr::Call(number) if Builtin::from_number(number).is_none() => {
                fail(Problem::UnknownFunction)
            }
            Instr::StoreSlot(slot) => {
                if slot.index() >= t.slots.len() {
                    return fail(Problem::OutOfRange);
                }
                s.first_store.get_or_insert(pc);
                s.stores.push((slot, pc));
                Ok(())
            }
            Instr::Now | Instr::AppOpen | Instr::Clear | Instr::Since => {
                s.first_known_read.get_or_insert(pc);
                let read = match instr {
                    Instr::AppOpen => Read::AppOpen,
                    Instr::Clear => Read::Clear,
                    _ => Read::Now,
                };
                s.reads.push((read, pc));
                Ok(())
            }
            Instr::Env(field) => {
                s.first_env_read.get_or_insert(pc);
                s.reads.push((Read::Env(field), pc));
                Ok(())
            }
            Instr::Resource(resource) => {
                if resource.index() >= t.resources.len() {
                    return fail(Problem::OutOfRange);
                }
                s.first_known_read.get_or_insert(pc);
                s.reads.push((Read::Resource(resource), pc));
                Ok(())
            }
            Instr::ResourceState { resource, ty } => {
                if resource.index() >= t.resources.len() {
                    return fail(Problem::OutOfRange);
                }
                match t.type_kind(ty) {
                    Some(TypeKind::Enum { .. }) if t.holds_exactly(ty, &crate::tables::RESOURCE_STATES) => {}
                    None => return fail(Problem::OutOfRange),
                    Some(_) => return fail(Problem::WrongKind),
                }
                s.first_known_read.get_or_insert(pc);
                s.reads.push((Read::Resource(resource), pc));
                Ok(())
            }
            Instr::Fact(fact) => {
                if fact.index() >= t.facts.len() {
                    return fail(Problem::OutOfRange);
                }
                s.first_known_read.get_or_insert(pc);
                s.reads.push((Read::Fact(fact), pc));
                Ok(())
            }
            Instr::SinceFact(of) => {
                match of {
                    FactRef::AppOpen => s.reads.push((Read::AppOpen, pc)),
                    FactRef::Clear => s.reads.push((Read::Clear, pc)),
                    FactRef::Host(fact) => match t.facts.get(fact.index()) {
                        None => return fail(Problem::OutOfRange),
                        Some(row) if !matches!(t.type_kind(row.ty), Some(TypeKind::Boolean)) => {
                            return fail(Problem::WrongKind);
                        }
                        Some(_) => s.reads.push((Read::Fact(fact), pc)),
                    },
                    FactRef::Derive(derive) => {
                        match t.derives.get(derive.index()) {
                            None => return fail(Problem::OutOfRange),
                            Some(row) if !row.fact => return fail(Problem::WrongKind),
                            Some(_) => {}
                        }
                        // The moment it became true is worked out with its
                        // value, so it is read as the derive is: it is state.
                        s.first_state_read.get_or_insert(pc);
                        s.reads.push((Read::Derive(derive), pc));
                        if s.latest_derive.is_none_or(|(latest, _)| derive > latest) {
                            s.latest_derive = Some((derive, pc));
                        }
                    }
                }
                s.first_known_read.get_or_insert(pc);
                s.reads.push((Read::Now, pc));
                Ok(())
            }
            Instr::Go { .. } | Instr::Back | Instr::Dismiss if t.router.is_some() => fail(Problem::NotWithRouter),
            Instr::Router(_) if t.router.is_none() => fail(Problem::NoRouter),
            Instr::Router(RouterOp::Path { route, count }) => match t.stack_routes.get(route.index()) {
                None => fail(Problem::OutOfRange),
                Some(row) if row.params.len != u32::from(count) => fail(Problem::WrongCount),
                Some(_) => Ok(()),
            },
            Instr::Router(RouterOp::Query(name)) if t.string(name).is_none() => fail(Problem::OutOfRange),
            Instr::Router(RouterOp::EntryPresented) => {
                s.reads.push((Read::EntryPresented, pc));
                Ok(())
            }
            Instr::Router(op) => {
                if op.grows() {
                    s.first_grow.get_or_insert(pc);
                }
                Ok(())
            }
            Instr::Go { route, .. } if route.index() >= t.routes.len() => fail(Problem::OutOfRange),
            Instr::Go { route, .. } => {
                if let Some(mark) = self.marks.routes.get_mut(route.index()) {
                    *mark = true;
                }
                s.first_request.get_or_insert(pc);
                s.first_client.get_or_insert(pc);
                s.first_go.get_or_insert(pc);
                Ok(())
            }
            Instr::Back | Instr::Dismiss => {
                s.first_request.get_or_insert(pc);
                s.first_leave.get_or_insert(pc);
                Ok(())
            }
            Instr::Exit => {
                s.first_request.get_or_insert(pc);
                s.first_exit.get_or_insert(pc);
                Ok(())
            }
            Instr::Answer => {
                s.first_request.get_or_insert(pc);
                s.first_answer.get_or_insert(pc);
                Ok(())
            }
            Instr::Valid(ty) => match t.type_kind(ty) {
                None => fail(Problem::OutOfRange),
                Some(TypeKind::Shape { .. }) if self.judged.shape(ty) => Ok(()),
                Some(TypeKind::Shape { .. }) => fail(Problem::NoRule),
                Some(_) => fail(Problem::WrongKind),
            },
            Instr::Problem(field) => {
                if field.index() >= t.fields.len() {
                    return fail(Problem::OutOfRange);
                }
                if self.judged.field(field) { Ok(()) } else { fail(Problem::NoRule) }
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::{Plan, Provides, SlotCarrierKind};
    use crate::{Builder, ObjectId, Seat};

    #[test]
    fn slot_placement_carrier_classifies_dark_light_and_legacy_scheme_fills() {
        let mut b = Builder::new("app", "slot-carrier-compat", 1);
        let dark = b.component("Outer$slot_scheme_dark_0");
        b.children(dark, ObjectId(0), Seat { after: None, order: 0 });
        let light = b.component("Outer$slot_scheme_light_1");
        b.children(light, ObjectId(0), Seat { after: None, order: 0 });
        let legacy = b.component("Outer$slot_scheme_2");
        b.children(legacy, ObjectId(0), Seat { after: None, order: 0 });
        let passthrough = b.component("Outer$slot_3");
        b.children(passthrough, ObjectId(0), Seat { after: None, order: 0 });
        let scoped = b.component("Outer$slot_scoped_4");
        b.children(scoped, ObjectId(0), Seat { after: None, order: 0 });
        let ctx = b.component("Outer$slot_ctx_5");
        let fwd = b.component("Outer$slot_fwd_6");
        let ordinary = b.component("Card");
        b.children(ordinary, ObjectId(0), Seat { after: None, order: 0 });
        let leaf_no_children = b.component("Outer$slot_scheme_7");

        let plan = Plan::load(b.finish(), &Provides::nothing()).expect("plan loads");
        assert_eq!(plan.slot_placement_carrier(dark), SlotCarrierKind::ColorAndDark);
        assert_eq!(plan.slot_placement_carrier(light), SlotCarrierKind::ColorAndLight);
        assert_eq!(plan.slot_placement_carrier(legacy), SlotCarrierKind::ColorOnly);
        assert_eq!(plan.slot_placement_carrier(passthrough), SlotCarrierKind::All);
        assert_eq!(plan.slot_placement_carrier(scoped), SlotCarrierKind::None);
        assert_eq!(plan.slot_placement_carrier(ctx), SlotCarrierKind::All);
        assert_eq!(plan.slot_placement_carrier(fwd), SlotCarrierKind::All);
        assert_eq!(plan.slot_placement_carrier(ordinary), SlotCarrierKind::None);
        assert_eq!(plan.slot_placement_carrier(leaf_no_children), SlotCarrierKind::None);
    }

    #[test]
    fn plan_limits_mobile_unchanged_and_desktop_admits_raised_caps() {
        use super::{LoadError, Problem, Table};
        use crate::limits::{
            AdmissionBudget, DESKTOP_MAX_PROPS, DESKTOP_MAX_VIEW_DEPTH, MAX_PROPS, MAX_VIEW_DEPTH,
            PlanLimits,
        };
        use crate::Arm;

        let mobile = PlanLimits::mobile();
        let desktop = PlanLimits::desktop();
        assert_eq!(mobile.max_props, MAX_PROPS);
        assert_eq!(mobile.max_view_depth, MAX_VIEW_DEPTH);
        assert_eq!(desktop.max_props, DESKTOP_MAX_PROPS);
        assert_eq!(desktop.max_view_depth, DESKTOP_MAX_VIEW_DEPTH);
        assert_eq!(mobile.budget(), AdmissionBudget::Mobile);
        assert_eq!(desktop.budget(), AdmissionBudget::Desktop);

        // Component with MAX_PROPS + 1 props: refused by mobile `Plan::load`, admitted by desktop budget.
        let mut b = Builder::new("app", "desktop-props-cap", 1);
        let root = b.component("Root");
        let num_ty = b.number();
        for idx in 0..=MAX_PROPS {
            b.value_prop(root, &format!("p{idx}"), num_ty);
        }
        let tables = b.finish();
        let err = Plan::load(tables.clone(), &Provides::nothing())
            .expect_err("Plan::load must keep mobile MAX_PROPS cap");
        assert!(
            matches!(&err, LoadError::Malformed(m) if m.table == Table::Components && m.field == "props" && m.problem == Problem::TooLarge),
            "unexpected error: {err:?}"
        );
        Plan::load_for_budget(tables, &Provides::nothing(), AdmissionBudget::Desktop)
            .expect("desktop budget must admit props up to DESKTOP_MAX_PROPS");

        // Component tree of depth MAX_VIEW_DEPTH + 1: refused by mobile `Plan::load`, admitted by desktop budget.
        let mut depth_b = Builder::new("app", "desktop-depth-cap", 1);
        let levels = MAX_VIEW_DEPTH.saturating_add(2);
        let mut comps = Vec::new();
        for idx in 0..levels {
            comps.push(depth_b.component(&format!("C{idx}")));
        }
        for pair in comps.windows(2) {
            let [parent, child] = *pair else { continue };
            depth_b.use_of(parent, ObjectId(0), Arm::Component(child, &[]));
        }
        let depth_tables = depth_b.finish();
        let depth_err = Plan::load(depth_tables.clone(), &Provides::nothing())
            .expect_err("Plan::load must keep mobile MAX_VIEW_DEPTH cap");
        assert!(
            matches!(&depth_err, LoadError::Malformed(m) if m.table == Table::Components && m.field == "regions" && m.problem == Problem::TooDeep),
            "unexpected depth error: {depth_err:?}"
        );
        Plan::load_for_budget(depth_tables, &Provides::nothing(), AdmissionBudget::Desktop)
            .expect("desktop budget must admit view depth up to DESKTOP_MAX_VIEW_DEPTH");
    }
}
