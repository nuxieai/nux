//! Shared single-element lowering data types and backend trait.
//!
//! `primer-compile` implements [`ElementLowering`] on its full in-process
//! `Lowering` handle; browser builds without `primer-compile` can still
//! inspect baseline rows ([`ElementObjectRow::from_plan`]) and install
//! worker-computed deltas via [`PrecomputedLowering`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use primer_plan::{
    BytesError, ComponentId, ElementAt, ElementId, ObjectId, Place, Plan, PlanKind, PlanLimits,
    Provides, RowId, StrId,
};

use crate::map::ElementKey;

/// One resolved engine property value on a lowered [`ElementObjectRow`].
///
/// Mirrors [`primer_plan::EngineValue`], with strings and asset names carried
/// inline as [`String`] rather than [`primer_plan::StrId`] indices so callers can
/// inspect, diff, or emit engine commands without mutating a compiled
/// [`Plan`]'s string table.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineValue {
    Number(f32),
    Unsigned(u32),
    Bool(bool),
    /// `0xAARRGGBB`.
    Color(u32),
    Text(String),
    Bytes(Vec<u8>),
    /// An object of the same element, by position.
    Object(u32),
    /// An asset of the scene file, by name.
    Asset(String),
}

/// One constant property on a lowered [`ElementObjectRow`].
#[derive(Debug, Clone, PartialEq)]
pub struct ConstantRow {
    /// The engine's property key.
    pub property: u16,
    pub value: EngineValue,
}

/// A newly lowered element subtree together with the in-memory compiled
/// [`Plan`] needed to evaluate runtime bindings (`rem`, `light-dark`, props,
/// state, `:disabled`, expressions) against each live board's current state.
#[derive(Debug, Clone, PartialEq)]
pub struct LoweredInsertPlan {
    /// Static object rows for each inserted element in view preorder.
    pub rows: Vec<Vec<ElementObjectRow>>,
    /// Compiled plan containing the spliced element subtree.
    pub plan: Plan,
    /// The target component's [`ComponentId`] inside [`Self::plan`].
    pub target_component: ComponentId,
    /// Exact [`ElementId`]s inside `plan.tables().elements` for the inserted
    /// subtree, in 1-to-1 preorder matching [`Self::rows`].
    pub inserted_elements: Vec<ElementId>,
    /// Mapping from original [`ElementLowering`] [`ComponentId`] to its
    /// [`ComponentId`] inside [`Self::plan`], matched by `(file, name)`.
    pub component_map: BTreeMap<ComponentId, ComponentId>,
}

fn validate_component_map(
    plan: &Plan,
    component_map: &BTreeMap<ComponentId, ComponentId>,
) -> Result<(), String> {
    let component_count = plan.tables().components.len();
    for (&orig, &mapped) in component_map {
        if mapped.index() >= component_count {
            return Err(format!(
                "insert plan component_map entry {:?} -> {:?} is out of range (components: {})",
                orig, mapped, component_count
            ));
        }
    }
    Ok(())
}

impl LoweredInsertPlan {
    /// The structural [`PlanLimits`] under which [`Self::plan`] was validated.
    pub fn limits(&self) -> PlanLimits {
        self.plan.limits()
    }

    /// The [`primer_plan::AdmissionBudget`] corresponding to [`Self::limits`].
    pub fn budget(&self) -> primer_plan::AdmissionBudget {
        self.plan.limits().budget()
    }

    /// Encodes [`Self::plan`] into canonical PRMP bytes for transport across
    /// process or Web Worker boundaries.
    pub fn encode_plan_bytes(&self) -> Result<Vec<u8>, BytesError> {
        primer_plan::encode_plan(self.plan.tables())
    }

    /// Decodes canonical PRMP bytes and validates them into a [`Plan`] under
    /// `limits`, granting the plan's declared features and required externs so
    /// runtimes without `primer-compile` can evaluate spliced insert plans.
    pub fn load_plan_bytes(plan_bytes: &[u8], limits: PlanLimits) -> Result<Plan, String> {
        let tables = primer_plan::decode_plan(plan_bytes)
            .map_err(|err| format!("failed to decode insert plan bytes: {err:?}"))?;
        let mut seen_features: BTreeSet<StrId> = BTreeSet::new();
        let mut features: Vec<String> = Vec::new();
        for row in &tables.features {
            if seen_features.insert(row.name)
                && let Some(name) = tables.string(row.name)
            {
                features.push(name.to_owned());
            }
        }
        let mut seen_externs: BTreeSet<(StrId, bool)> = BTreeSet::new();
        let mut externs: Vec<(String, Place)> = Vec::new();
        for row in &tables.externs {
            if row.answer.is_none() && !row.source {
                continue;
            }
            let is_server = matches!(row.place, Place::Server);
            if seen_externs.insert((row.name, is_server))
                && let Some(name) = tables.string(row.name)
            {
                externs.push((name.to_owned(), row.place));
            }
        }
        let mut provides = Provides::new(features).performing(externs);
        if tables.header.kind == PlanKind::Server {
            provides = provides.on_server();
        }
        Plan::load_with_limits(tables, &provides, limits)
            .map_err(|err| format!("failed to load insert plan: {err:?}"))
    }

    /// Extracts the static [`ElementObjectRow`]s for `inserted_elements` inside
    /// `target_component` of `plan`, validating that `inserted_elements` forms
    /// a non-empty contiguous preorder subtree range within `target_component`.
    pub fn rows_from_plan(
        plan: &Plan,
        target_component: ComponentId,
        inserted_elements: &[ElementId],
    ) -> Result<Vec<Vec<ElementObjectRow>>, String> {
        let tables = plan.tables();
        if target_component.index() >= tables.components.len() {
            return Err(format!(
                "insert plan target component {:?} is out of range (components: {})",
                target_component,
                tables.components.len()
            ));
        }
        let Some(&first_elem) = inserted_elements.first() else {
            return Err("insert plan must contain at least one inserted element".to_owned());
        };
        let first = tables
            .elements
            .partition_point(|el| el.component < target_component);
        let end = tables
            .elements
            .partition_point(|el| el.component <= target_component);
        let start_abs = first_elem.index();
        let end_abs = start_abs
            .checked_add(inserted_elements.len())
            .ok_or_else(|| "insert plan element range overflows usize".to_owned())?;
        if start_abs < first || end_abs > end {
            return Err(format!(
                "insert plan element range [{start_abs}..{end_abs}) does not belong to target component {:?}",
                target_component
            ));
        }
        let mut rows = Vec::with_capacity(inserted_elements.len());
        for (offset, &elem_id) in inserted_elements.iter().enumerate() {
            let expected_abs = start_abs
                .checked_add(offset)
                .ok_or_else(|| format!("insert plan element {:?} index overflow", elem_id))?;
            if elem_id.index() != expected_abs {
                return Err(format!(
                    "insert plan elements must form a contiguous preorder range: expected ElementId({expected_abs}) at offset {offset}, found {:?}",
                    elem_id
                ));
            }
            if offset > 0 {
                let Some(el_row) = tables.elements.get(expected_abs) else {
                    return Err(format!(
                        "insert plan element {:?} missing from plan elements table",
                        elem_id
                    ));
                };
                match el_row.at {
                    ElementAt::Under { element, .. }
                        if element.index() >= start_abs && element.index() < expected_abs => {}
                    _ => {
                        return Err(format!(
                            "insert plan element {:?} at offset {offset} is not a preorder descendant of root {:?}",
                            elem_id, first_elem
                        ));
                    }
                }
            }
            let rel_idx_usize = expected_abs.checked_sub(first).ok_or_else(|| {
                format!("insert plan element {:?} relative index underflow", elem_id)
            })?;
            let rel_idx = u32::try_from(rel_idx_usize).map_err(|_| {
                format!("insert plan element {:?} relative index overflow", elem_id)
            })?;
            let elem_key = ElementKey {
                component: target_component,
                element: rel_idx,
            };
            let obj_rows = ElementObjectRow::from_plan(plan, elem_key).ok_or_else(|| {
                format!(
                    "insert plan element {:?} missing object rows in target component {:?}",
                    elem_id, target_component
                )
            })?;
            rows.push(obj_rows);
        }
        for trailing_idx in end_abs..end {
            if let Some(next_row) = tables.elements.get(trailing_idx)
                && let ElementAt::Under { element, .. } = next_row.at
                && element.index() >= start_abs
                && element.index() < end_abs
            {
                return Err(format!(
                    "insert plan element range [{start_abs}..{end_abs}) truncates subtree before descendant ElementId({trailing_idx})"
                ));
            }
        }
        Ok(rows)
    }

    /// Constructs a validated [`LoweredInsertPlan`] from a loaded [`Plan`],
    /// deriving [`Self::rows`] directly from `plan` in `inserted_elements`
    /// order.
    pub fn from_plan(
        plan: Plan,
        target_component: ComponentId,
        inserted_elements: Vec<ElementId>,
        component_map: BTreeMap<ComponentId, ComponentId>,
    ) -> Result<Self, String> {
        validate_component_map(&plan, &component_map)?;
        let rows = Self::rows_from_plan(&plan, target_component, &inserted_elements)?;
        Ok(Self {
            rows,
            plan,
            target_component,
            inserted_elements,
            component_map,
        })
    }

    /// Decodes canonical PRMP `plan_bytes` under `limits` and constructs a
    /// validated [`LoweredInsertPlan`] with [`Self::rows`] derived from the
    /// loaded plan.
    pub fn from_plan_bytes(
        plan_bytes: &[u8],
        target_component: ComponentId,
        inserted_elements: Vec<ElementId>,
        component_map: BTreeMap<ComponentId, ComponentId>,
        limits: PlanLimits,
    ) -> Result<Self, String> {
        let plan = Self::load_plan_bytes(plan_bytes, limits)?;
        Self::from_plan(plan, target_component, inserted_elements, component_map)
    }

    /// Decodes canonical PRMP `plan_bytes` under `limits`, constructs a
    /// [`LoweredInsertPlan`] using caller-supplied `rows`, and verifies that
    /// `rows` match the plan's actual element rows 1-to-1.
    pub fn from_plan_bytes_with_rows(
        rows: Vec<Vec<ElementObjectRow>>,
        plan_bytes: &[u8],
        target_component: ComponentId,
        inserted_elements: Vec<ElementId>,
        component_map: BTreeMap<ComponentId, ComponentId>,
        limits: PlanLimits,
    ) -> Result<Self, String> {
        let plan = Self::load_plan_bytes(plan_bytes, limits)?;
        let insert_plan = Self {
            rows,
            plan,
            target_component,
            inserted_elements,
            component_map,
        };
        insert_plan.validate()?;
        Ok(insert_plan)
    }

    /// Verifies internal consistency of [`Self::target_component`],
    /// [`Self::component_map`], [`Self::inserted_elements`], and [`Self::rows`]
    /// against [`Self::plan`].
    pub fn validate(&self) -> Result<(), String> {
        validate_component_map(&self.plan, &self.component_map)?;
        let expected_rows =
            Self::rows_from_plan(&self.plan, self.target_component, &self.inserted_elements)?;
        if self.rows != expected_rows {
            return Err(format!(
                "insert plan rows (len {}) do not match compiled plan elements (len {})",
                self.rows.len(),
                expected_rows.len()
            ));
        }
        Ok(())
    }
}

/// One lowered engine object of an element, in tree order (parents first),
/// carrying its resolved constants directly.
#[derive(Debug, Clone, PartialEq)]
pub struct ElementObjectRow {
    /// The engine's type key.
    pub kind: u16,
    /// Its parent, by position among the element's objects before it. `None`
    /// for the first object (whose parent is the element's place) or for an
    /// unnamed parentless definition object (such as a transition interpolator).
    pub parent: Option<u32>,
    /// The constants this object is made with.
    pub constants: Vec<ConstantRow>,
    /// The plan's object this is, when the plan names it.
    pub object: Option<ObjectId>,
}

impl ElementObjectRow {
    /// Reads the lowered [`ElementObjectRow`]s for `element` from a compiled
    /// [`Plan`], resolving every [`primer_plan::ConstantRow`] and
    /// [`primer_plan::StrId`] inline.
    pub fn from_plan(plan: &Plan, element: ElementKey) -> Option<Vec<ElementObjectRow>> {
        let tables = plan.tables();
        let elements = tables.elements_of(element.component)?;
        let row = elements.get(usize::try_from(element.element).ok()?)?;
        let obj_start = usize::try_from(row.objects.start).ok()?;
        let obj_end = usize::try_from(row.objects.end()?).ok()?;
        let objects = tables.element_objects.get(obj_start..obj_end)?;
        let mut out = Vec::with_capacity(objects.len());
        for obj in objects {
            let const_start = usize::try_from(obj.constants.start).ok()?;
            let const_end = usize::try_from(obj.constants.end()?).ok()?;
            let raw_consts = tables.constants.get(const_start..const_end)?;
            let mut constants = Vec::with_capacity(raw_consts.len());
            for c in raw_consts {
                let value = match &c.value {
                    primer_plan::EngineValue::Number(v) => EngineValue::Number(*v),
                    primer_plan::EngineValue::Unsigned(v) => EngineValue::Unsigned(*v),
                    primer_plan::EngineValue::Bool(v) => EngineValue::Bool(*v),
                    primer_plan::EngineValue::Color(v) => EngineValue::Color(*v),
                    primer_plan::EngineValue::Text(id) => {
                        EngineValue::Text(tables.string(*id).unwrap_or_default().to_owned())
                    }
                    primer_plan::EngineValue::Bytes(bytes) => EngineValue::Bytes(bytes.clone()),
                    primer_plan::EngineValue::Object(pos) => EngineValue::Object(*pos),
                    primer_plan::EngineValue::Asset(id) => {
                        EngineValue::Asset(tables.string(*id).unwrap_or_default().to_owned())
                    }
                };
                constants.push(ConstantRow {
                    property: c.property,
                    value,
                });
            }
            out.push(ElementObjectRow {
                kind: obj.kind,
                parent: obj.parent,
                constants,
                object: obj.object,
            });
        }
        Some(out)
    }
}

/// Single-element live lowering backend consumed by `editor::nux_scene`.
///
/// Implemented by `primer_compile::lowering::Lowering` when the compiler is
/// linked, and by [`PrecomputedLowering`] when precompiled deltas arrive from
/// the lazy `primer-compiler-wasm` Web Worker.
pub trait ElementLowering: fmt::Debug + Send + Sync {
    /// Lower writing a literal look property on `element`.
    fn with_look(
        &self,
        element: ElementKey,
        property: &str,
        value: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String>;

    /// Lower removing a look property from `element`'s own line.
    fn without_look(
        &self,
        element: ElementKey,
        property: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String>;

    /// Lower replacing a `text` element's literal words.
    fn with_words(
        &self,
        element: ElementKey,
        words: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String>;

    /// Lower a newly inserted literal element subtree.
    fn new_element(
        &self,
        component: ComponentId,
        parent_element: Option<u32>,
        source: &str,
    ) -> Result<Vec<Vec<ElementObjectRow>>, String>;

    /// Lower a newly inserted element subtree together with a compiled plan for
    /// runtime bindings.
    fn new_element_plan(
        &self,
        component: ComponentId,
        parent_element: Option<u32>,
        source: &str,
    ) -> Result<LoweredInsertPlan, String>;
}

impl<T: ElementLowering + ?Sized> ElementLowering for Arc<T> {
    fn with_look(
        &self,
        element: ElementKey,
        property: &str,
        value: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String> {
        (**self).with_look(element, property, value)
    }

    fn without_look(
        &self,
        element: ElementKey,
        property: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String> {
        (**self).without_look(element, property)
    }

    fn with_words(
        &self,
        element: ElementKey,
        words: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String> {
        (**self).with_words(element, words)
    }

    fn new_element(
        &self,
        component: ComponentId,
        parent_element: Option<u32>,
        source: &str,
    ) -> Result<Vec<Vec<ElementObjectRow>>, String> {
        (**self).new_element(component, parent_element, source)
    }

    fn new_element_plan(
        &self,
        component: ComponentId,
        parent_element: Option<u32>,
        source: &str,
    ) -> Result<LoweredInsertPlan, String> {
        (**self).new_element_plan(component, parent_element, source)
    }
}

impl<T: ElementLowering + ?Sized> ElementLowering for Box<T> {
    fn with_look(
        &self,
        element: ElementKey,
        property: &str,
        value: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String> {
        (**self).with_look(element, property, value)
    }

    fn without_look(
        &self,
        element: ElementKey,
        property: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String> {
        (**self).without_look(element, property)
    }

    fn with_words(
        &self,
        element: ElementKey,
        words: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String> {
        (**self).with_words(element, words)
    }

    fn new_element(
        &self,
        component: ComponentId,
        parent_element: Option<u32>,
        source: &str,
    ) -> Result<Vec<Vec<ElementObjectRow>>, String> {
        (**self).new_element(component, parent_element, source)
    }

    fn new_element_plan(
        &self,
        component: ComponentId,
        parent_element: Option<u32>,
        source: &str,
    ) -> Result<LoweredInsertPlan, String> {
        (**self).new_element_plan(component, parent_element, source)
    }
}

/// Updated element rows returned by a single-element lowering operation.
pub type LoweredElementRows = Vec<(ElementKey, Vec<ElementObjectRow>)>;

/// Lookup key for precomputed element insertions: `(component, parent_element, source)`.
pub type InsertKey = (ComponentId, Option<u32>, String);

/// Precomputed single-element lowering table supplied via JSON (e.g. from the
/// lazy `primer-compiler-wasm` Web Worker) so `NuxScene` can apply live edits
/// without linking `primer-compile` in-process.
///
/// Entries in [`Self::insert_plans`] satisfy both
/// [`ElementLowering::new_element_plan`] and [`ElementLowering::new_element`]
/// (taking precedence over [`Self::inserts`] so static rows and insert plans
/// stay consistent for the same [`InsertKey`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrecomputedLowering {
    pub looks: BTreeMap<(ElementKey, String, String), LoweredElementRows>,
    pub removed_looks: BTreeMap<(ElementKey, String), LoweredElementRows>,
    pub words: BTreeMap<(ElementKey, String), LoweredElementRows>,
    pub inserts: BTreeMap<InsertKey, Vec<Vec<ElementObjectRow>>>,
    pub insert_plans: BTreeMap<InsertKey, LoweredInsertPlan>,
}

impl PrecomputedLowering {
    /// Creates an empty precomputed lowering table.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.looks.is_empty()
            && self.removed_looks.is_empty()
            && self.words.is_empty()
            && self.inserts.is_empty()
            && self.insert_plans.is_empty()
    }

    /// Merges another precomputed delta batch into `self`, with newer entries
    /// winning for the same key.
    ///
    /// Incoming static `inserts` invalidate stale `insert_plans` for the same
    /// key (and incoming `insert_plans` invalidate stale `inserts`) before
    /// extending, so a newer static-only delta never stays shadowed by an
    /// obsolete dynamic plan.
    pub fn merge(&mut self, other: Self) {
        self.looks.extend(other.looks);
        self.removed_looks.extend(other.removed_looks);
        self.words.extend(other.words);
        for key in other.inserts.keys() {
            self.insert_plans.remove(key);
        }
        for key in other.insert_plans.keys() {
            self.inserts.remove(key);
        }
        self.inserts.extend(other.inserts);
        self.insert_plans.extend(other.insert_plans);
    }

    /// Records a precomputed look-property edit delta.
    pub fn insert_look(
        &mut self,
        element: ElementKey,
        property: impl Into<String>,
        value: impl Into<String>,
        rows: LoweredElementRows,
    ) {
        self.looks
            .insert((element, property.into(), value.into()), rows);
    }

    /// Records a precomputed look-property removal delta.
    pub fn insert_removed_look(
        &mut self,
        element: ElementKey,
        property: impl Into<String>,
        rows: LoweredElementRows,
    ) {
        self.removed_looks.insert((element, property.into()), rows);
    }

    /// Records a precomputed text-content edit delta.
    pub fn insert_words(
        &mut self,
        element: ElementKey,
        words: impl Into<String>,
        rows: LoweredElementRows,
    ) {
        self.words.insert((element, words.into()), rows);
    }

    /// Records precomputed static rows for an inserted element subtree,
    /// invalidating any stale [`LoweredInsertPlan`] for the same key.
    pub fn insert_element(
        &mut self,
        component: ComponentId,
        parent_element: Option<u32>,
        source: impl Into<String>,
        rows: Vec<Vec<ElementObjectRow>>,
    ) {
        let key = (component, parent_element, source.into());
        self.insert_plans.remove(&key);
        self.inserts.insert(key, rows);
    }

    /// Records a precomputed [`LoweredInsertPlan`] for a dynamic element insert,
    /// invalidating any stale static rows for the same key.
    pub fn insert_element_plan(
        &mut self,
        component: ComponentId,
        parent_element: Option<u32>,
        source: impl Into<String>,
        plan: LoweredInsertPlan,
    ) {
        let key = (component, parent_element, source.into());
        self.inserts.remove(&key);
        self.insert_plans.insert(key, plan);
    }

    /// Looks up a precomputed [`LoweredInsertPlan`] by `(component, parent_element, source)`.
    pub fn insert_plan(
        &self,
        component: ComponentId,
        parent_element: Option<u32>,
        source: &str,
    ) -> Option<&LoweredInsertPlan> {
        self.insert_plans
            .get(&(component, parent_element, source.to_owned()))
    }

    /// Returns all precomputed dynamic insert plans keyed by [`InsertKey`].
    pub fn insert_plans(&self) -> &BTreeMap<InsertKey, LoweredInsertPlan> {
        &self.insert_plans
    }
}

impl ElementLowering for PrecomputedLowering {
    fn with_look(
        &self,
        element: ElementKey,
        property: &str,
        value: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String> {
        self.looks
            .get(&(element, property.to_owned(), value.to_owned()))
            .cloned()
            .ok_or_else(|| {
                format!(
                    "precomputed lowering has no entry for look `{property}={value}` on {:?}#{}",
                    element.component, element.element
                )
            })
    }

    fn without_look(
        &self,
        element: ElementKey,
        property: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String> {
        self.removed_looks
            .get(&(element, property.to_owned()))
            .cloned()
            .ok_or_else(|| {
                format!(
                    "precomputed lowering has no removal entry for look `{property}` on {:?}#{}",
                    element.component, element.element
                )
            })
    }

    fn with_words(
        &self,
        element: ElementKey,
        words: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String> {
        self.words
            .get(&(element, words.to_owned()))
            .cloned()
            .ok_or_else(|| {
                format!(
                    "precomputed lowering has no words entry for {:?}#{}",
                    element.component, element.element
                )
            })
    }

    fn new_element(
        &self,
        component: ComponentId,
        parent_element: Option<u32>,
        source: &str,
    ) -> Result<Vec<Vec<ElementObjectRow>>, String> {
        let key = (component, parent_element, source.to_owned());
        if let Some(plan) = self.insert_plans.get(&key) {
            return Ok(plan.rows.clone());
        }
        if let Some(rows) = self.inserts.get(&key) {
            return Ok(rows.clone());
        }
        Err(format!(
            "precomputed lowering has no insert entry for {:?} under {parent_element:?}",
            component
        ))
    }

    fn new_element_plan(
        &self,
        component: ComponentId,
        parent_element: Option<u32>,
        source: &str,
    ) -> Result<LoweredInsertPlan, String> {
        self.insert_plans
            .get(&(component, parent_element, source.to_owned()))
            .cloned()
            .ok_or_else(|| {
                format!(
                    "precomputed lowering has no insert plan entry for {:?} under {parent_element:?}",
                    component
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use primer_plan::{Builder, MadeObject, Seat, limits::MAX_PROPS};

    use super::*;

    #[derive(Debug)]
    struct SamplePlan {
        plan: Plan,
        comp_a: ComponentId,
        comp_b: ComponentId,
        a_el: ElementId,
        b_root: ElementId,
        b_child: ElementId,
        b_grandchild: ElementId,
        b_sibling: ElementId,
    }

    fn build_sample_plan(with_feature_and_extern: bool) -> Result<SamplePlan, String> {
        let mut b = Builder::new("app", "insert-plan-test", 1);
        let text_ty = b.text();
        if with_feature_and_extern {
            let answer_shape = b.shape(&[("status", text_ty)]);
            b.feature("camera");
            b.declare_told("log_event", &[], Place::Client);
            b.declare_answered("check_access", &[], Place::Client, answer_shape);
            b.declare_source("user_tier", &[], Place::Server, answer_shape);
        }
        let comp_a = b.component("CompA");
        let comp_b = b.component("CompB");
        let b_root_obj = b.object(comp_b, "b_root");
        let label_str = b.string("Inserted");
        let leaf_str = b.string("Leaf");
        let sibling_str = b.string("Sibling");
        let asset_str = b.string("assets/hero.png");
        let a_el = b.element(
            comp_a,
            ElementAt::Instance {
                holder: ObjectId(0),
                seat: Seat {
                    after: None,
                    order: 0,
                },
            },
            &[MadeObject {
                kind: 10,
                parent: None,
                object: None,
                constants: &[(1, primer_plan::EngineValue::Unsigned(1))],
            }],
        );
        let b_root = b.element(
            comp_b,
            ElementAt::Instance {
                holder: ObjectId(0),
                seat: Seat {
                    after: None,
                    order: 0,
                },
            },
            &[
                MadeObject {
                    kind: 20,
                    parent: None,
                    object: Some(b_root_obj),
                    constants: &[
                        (2, primer_plan::EngineValue::Number(16.5)),
                        (3, primer_plan::EngineValue::Bool(true)),
                        (4, primer_plan::EngineValue::Color(0xFF11_2233)),
                    ],
                },
                MadeObject {
                    kind: 21,
                    parent: Some(0),
                    object: None,
                    constants: &[
                        (5, primer_plan::EngineValue::Bytes(vec![1, 2, 3])),
                        (6, primer_plan::EngineValue::Object(0)),
                        (7, primer_plan::EngineValue::Asset(asset_str)),
                    ],
                },
            ],
        );
        let b_child = b.element(
            comp_b,
            ElementAt::Under {
                element: b_root,
                position: 1,
            },
            &[MadeObject {
                kind: 30,
                parent: None,
                object: None,
                constants: &[(8, primer_plan::EngineValue::Text(label_str))],
            }],
        );
        let b_grandchild = b.element(
            comp_b,
            ElementAt::Under {
                element: b_child,
                position: 0,
            },
            &[MadeObject {
                kind: 31,
                parent: None,
                object: None,
                constants: &[(9, primer_plan::EngineValue::Text(leaf_str))],
            }],
        );
        let b_sibling = b.element(
            comp_b,
            ElementAt::Instance {
                holder: ObjectId(0),
                seat: Seat {
                    after: None,
                    order: 1,
                },
            },
            &[MadeObject {
                kind: 32,
                parent: None,
                object: None,
                constants: &[(10, primer_plan::EngineValue::Text(sibling_str))],
            }],
        );
        let tables = b.finish();
        let provides = if with_feature_and_extern {
            Provides::new(["camera"]).performing([
                ("check_access", Place::Client),
                ("user_tier", Place::Server),
            ])
        } else {
            Provides::nothing()
        };
        let plan = Plan::load(tables, &provides).map_err(|err| format!("{err:?}"))?;
        Ok(SamplePlan {
            plan,
            comp_a,
            comp_b,
            a_el,
            b_root,
            b_child,
            b_grandchild,
            b_sibling,
        })
    }

    #[test]
    fn precomputed_lowering_dispatches_and_merges_entries() {
        let key = ElementKey {
            component: ComponentId(0),
            element: 1,
        };
        let row = ElementObjectRow {
            kind: 42,
            parent: None,
            constants: vec![ConstantRow {
                property: 7,
                value: EngineValue::Number(0.5),
            }],
            object: None,
        };
        let built_sample = build_sample_plan(false);
        assert!(
            built_sample.is_ok(),
            "sample plan must load: {built_sample:?}"
        );
        let Ok(SamplePlan {
            plan,
            comp_a,
            comp_b,
            b_root,
            b_child,
            b_grandchild,
            ..
        }) = built_sample
        else {
            return;
        };
        let mut comp_map = BTreeMap::new();
        comp_map.insert(ComponentId(0), comp_a);
        comp_map.insert(ComponentId(1), comp_b);
        let built = LoweredInsertPlan::from_plan(
            plan,
            comp_b,
            vec![b_root, b_child, b_grandchild],
            comp_map,
        );
        assert!(built.is_ok(), "from_plan failed: {built:?}");
        let Ok(insert_plan) = built else {
            return;
        };

        let mut lowering = PrecomputedLowering::new();
        assert!(lowering.is_empty());

        // A table with only `insert_plans` must not report `is_empty()`.
        let mut plan_only = PrecomputedLowering::new();
        plan_only.insert_element_plan(
            comp_b,
            Some(0),
            "box\n  text \"Inserted\"",
            insert_plan.clone(),
        );
        assert!(!plan_only.is_empty());
        assert_eq!(
            plan_only.insert_plan(comp_b, Some(0), "box\n  text \"Inserted\""),
            Some(&insert_plan)
        );
        assert_eq!(plan_only.insert_plans().len(), 1);

        let mut delta = PrecomputedLowering::new();
        delta.insert_look(key, "opacity", "0.5", vec![(key, vec![row.clone()])]);
        delta.insert_removed_look(key, "opacity", vec![(key, Vec::new())]);
        delta.insert_words(key, "Hi", vec![(key, vec![row.clone()])]);
        delta.insert_element(
            ComponentId(0),
            Some(0),
            "text \"Hi\"",
            vec![vec![row.clone()]],
        );
        // Static insert under same key as `plan_only`: merging `plan_only` afterwards
        // replaces the stale static rows with the newer dynamic plan.
        delta.insert_element(
            comp_b,
            Some(0),
            "box\n  text \"Inserted\"",
            vec![vec![row.clone()]],
        );
        lowering.merge(delta);
        lowering.merge(plan_only);
        assert!(!lowering.is_empty());
        assert!(!lowering.inserts.contains_key(&(
            comp_b,
            Some(0),
            "box\n  text \"Inserted\"".to_owned()
        )));

        let trait_obj: Arc<dyn ElementLowering> = Arc::new(lowering.clone());
        assert_eq!(
            trait_obj.with_look(key, "opacity", "0.5"),
            Ok(vec![(key, vec![row.clone()])])
        );
        assert_eq!(
            trait_obj.without_look(key, "opacity"),
            Ok(vec![(key, Vec::new())])
        );
        assert_eq!(
            trait_obj.with_words(key, "Hi"),
            Ok(vec![(key, vec![row.clone()])])
        );
        assert_eq!(
            trait_obj.new_element(ComponentId(0), Some(0), "text \"Hi\""),
            Ok(vec![vec![row.clone()]])
        );
        assert_eq!(
            trait_obj.new_element_plan(comp_b, Some(0), "box\n  text \"Inserted\""),
            Ok(insert_plan.clone())
        );
        assert_eq!(
            trait_obj.new_element(comp_b, Some(0), "box\n  text \"Inserted\""),
            Ok(insert_plan.rows.clone())
        );

        let boxed: Box<dyn ElementLowering> = Box::new(lowering.clone());
        assert_eq!(
            boxed.new_element_plan(comp_b, Some(0), "box\n  text \"Inserted\""),
            Ok(insert_plan.clone())
        );

        // Reverse merge order: a newer static-only delta for the same key must
        // invalidate the obsolete dynamic plan so newer rows win.
        let newer_row = ElementObjectRow {
            kind: 99,
            parent: None,
            constants: vec![ConstantRow {
                property: 1,
                value: EngineValue::Unsigned(7),
            }],
            object: None,
        };
        let mut static_override = PrecomputedLowering::new();
        static_override.insert_element(
            comp_b,
            Some(0),
            "box\n  text \"Inserted\"",
            vec![vec![newer_row.clone()]],
        );
        lowering.merge(static_override);
        assert_eq!(
            lowering.new_element(comp_b, Some(0), "box\n  text \"Inserted\""),
            Ok(vec![vec![newer_row.clone()]])
        );
        assert!(
            lowering
                .new_element_plan(comp_b, Some(0), "box\n  text \"Inserted\"")
                .is_err()
        );

        // Direct mutators keep `inserts` and `insert_plans` mutually consistent.
        lowering.insert_element_plan(
            comp_b,
            Some(0),
            "box\n  text \"Inserted\"",
            insert_plan.clone(),
        );
        assert_eq!(
            lowering.new_element_plan(comp_b, Some(0), "box\n  text \"Inserted\""),
            Ok(insert_plan.clone())
        );
        lowering.insert_element(comp_b, Some(0), "box\n  text \"Inserted\"", vec![vec![row]]);
        assert!(
            lowering
                .new_element_plan(comp_b, Some(0), "box\n  text \"Inserted\"")
                .is_err()
        );

        // Same-batch merge carrying both `inserts` and `insert_plans` preserves the incoming plan.
        let mut both_batch = PrecomputedLowering::new();
        both_batch.inserts.insert(
            (comp_b, Some(0), "box\n  text \"Inserted\"".to_owned()),
            insert_plan.rows.clone(),
        );
        both_batch.insert_plans.insert(
            (comp_b, Some(0), "box\n  text \"Inserted\"".to_owned()),
            insert_plan.clone(),
        );
        lowering.merge(both_batch);
        assert_eq!(
            lowering.new_element_plan(comp_b, Some(0), "box\n  text \"Inserted\""),
            Ok(insert_plan.clone())
        );
        assert_eq!(
            lowering.new_element(comp_b, Some(0), "box\n  text \"Inserted\""),
            Ok(insert_plan.rows)
        );

        assert!(trait_obj.with_look(key, "opacity", "1").is_err());
        assert!(
            trait_obj
                .new_element_plan(ComponentId(0), Some(0), "text \"Hi\"")
                .is_err()
        );
        assert!(
            trait_obj
                .new_element_plan(comp_b, None, "box\n  text \"Inserted\"")
                .is_err()
        );
        assert!(
            trait_obj
                .new_element_plan(comp_b, Some(99), "box\n  text \"Inserted\"")
                .is_err()
        );
    }

    #[test]
    fn lowered_insert_plan_roundtrips_bytes_and_validates_invariants() {
        let built_sample = build_sample_plan(true);
        assert!(
            built_sample.is_ok(),
            "sample plan must load: {built_sample:?}"
        );
        let Ok(SamplePlan {
            plan,
            comp_a,
            comp_b,
            a_el,
            b_root,
            b_child,
            b_grandchild,
            b_sibling,
        }) = built_sample
        else {
            return;
        };
        let mut comp_map = BTreeMap::new();
        comp_map.insert(ComponentId(4), comp_a);
        comp_map.insert(ComponentId(9), comp_b);

        let built = LoweredInsertPlan::from_plan(
            plan.clone(),
            comp_b,
            vec![b_root, b_child, b_grandchild],
            comp_map.clone(),
        );
        assert!(built.is_ok(), "from_plan failed: {built:?}");
        let Ok(original) = built else {
            return;
        };
        assert_eq!(original.limits(), PlanLimits::mobile());
        assert_eq!(original.budget(), primer_plan::AdmissionBudget::Mobile);
        assert_eq!(original.validate(), Ok(()));
        assert_eq!(original.rows.len(), 3);

        let encoded = original.encode_plan_bytes();
        assert!(encoded.is_ok(), "encode_plan_bytes failed: {encoded:?}");
        let Ok(plan_bytes) = encoded else {
            return;
        };

        let decoded = LoweredInsertPlan::from_plan_bytes(
            &plan_bytes,
            comp_b,
            vec![b_root, b_child, b_grandchild],
            comp_map.clone(),
            PlanLimits::mobile(),
        );
        assert_eq!(decoded, Ok(original.clone()));

        let decoded_with_rows = LoweredInsertPlan::from_plan_bytes_with_rows(
            original.rows.clone(),
            &plan_bytes,
            comp_b,
            vec![b_root, b_child, b_grandchild],
            comp_map.clone(),
            PlanLimits::mobile(),
        );
        assert_eq!(decoded_with_rows, Ok(original.clone()));

        // Tampered rows are rejected.
        let mut tampered_rows = original.rows.clone();
        tampered_rows.pop();
        assert!(
            LoweredInsertPlan::from_plan_bytes_with_rows(
                tampered_rows,
                &plan_bytes,
                comp_b,
                vec![b_root, b_child, b_grandchild],
                comp_map.clone(),
                PlanLimits::mobile(),
            )
            .is_err()
        );

        // A complete single-leaf subtree (`b_sibling`) is valid on its own.
        assert!(
            LoweredInsertPlan::from_plan(plan.clone(), comp_b, vec![b_sibling], comp_map.clone())
                .is_ok()
        );

        // Invalid target component, empty elements, duplicate elements, reversed order,
        // non-contiguous gap, truncated subtree, unrelated sibling included in range,
        // wrong component element, out-of-range component_map target, and corrupt bytes
        // are all rejected.
        assert!(
            LoweredInsertPlan::from_plan(
                plan.clone(),
                ComponentId(99),
                vec![b_sibling],
                comp_map.clone(),
            )
            .is_err()
        );
        assert!(
            LoweredInsertPlan::from_plan(plan.clone(), comp_b, Vec::new(), comp_map.clone())
                .is_err()
        );
        assert!(
            LoweredInsertPlan::from_plan(
                plan.clone(),
                comp_b,
                vec![b_root, b_root],
                comp_map.clone(),
            )
            .is_err()
        );
        assert!(
            LoweredInsertPlan::from_plan(
                plan.clone(),
                comp_b,
                vec![b_child, b_root],
                comp_map.clone(),
            )
            .is_err()
        );
        assert!(
            LoweredInsertPlan::from_plan(
                plan.clone(),
                comp_b,
                vec![b_root, b_grandchild],
                comp_map.clone(),
            )
            .is_err()
        );
        // Truncated subtree (omitting `b_grandchild`) must be rejected.
        let truncated = LoweredInsertPlan::from_plan(
            plan.clone(),
            comp_b,
            vec![b_root, b_child],
            comp_map.clone(),
        );
        assert!(
            matches!(&truncated, Err(msg) if msg.contains("truncates subtree")),
            "expected truncation error, got: {truncated:?}"
        );
        assert!(
            LoweredInsertPlan::from_plan(
                plan.clone(),
                comp_b,
                vec![b_root, b_child, b_grandchild, b_sibling],
                comp_map.clone(),
            )
            .is_err()
        );
        assert!(
            LoweredInsertPlan::from_plan(plan.clone(), comp_b, vec![a_el], comp_map.clone())
                .is_err()
        );
        let mut bad_map = BTreeMap::new();
        bad_map.insert(ComponentId(0), ComponentId(42));
        assert!(LoweredInsertPlan::from_plan(plan, comp_b, vec![b_sibling], bad_map).is_err());
        assert!(
            LoweredInsertPlan::from_plan_bytes(
                b"not-a-plan",
                comp_b,
                vec![b_sibling],
                comp_map,
                PlanLimits::mobile(),
            )
            .is_err()
        );
    }

    #[test]
    fn lowered_insert_plan_roundtrips_desktop_budget_limits() {
        let mut b = Builder::new("app", "desktop-budget-insert", 1);
        let num_ty = b.number();
        let root = b.component("DesktopRoot");
        for idx in 0..=MAX_PROPS {
            b.value_prop(root, &format!("p{idx}"), num_ty);
        }
        let el = b.element(
            root,
            ElementAt::Instance {
                holder: ObjectId(0),
                seat: Seat {
                    after: None,
                    order: 0,
                },
            },
            &[MadeObject {
                kind: 12,
                parent: None,
                object: None,
                constants: &[(1, primer_plan::EngineValue::Number(1.0))],
            }],
        );
        let loaded = Plan::load_for_budget(
            b.finish(),
            &Provides::nothing(),
            primer_plan::AdmissionBudget::Desktop,
        );
        assert!(loaded.is_ok(), "desktop plan must load: {loaded:?}");
        let Ok(desktop_plan) = loaded else {
            return;
        };
        let mut comp_map = BTreeMap::new();
        comp_map.insert(ComponentId(0), root);
        let built = LoweredInsertPlan::from_plan(desktop_plan, root, vec![el], comp_map.clone());
        assert!(built.is_ok(), "from_plan desktop failed: {built:?}");
        let Ok(insert_plan) = built else {
            return;
        };
        assert_eq!(insert_plan.limits(), PlanLimits::desktop());
        assert_eq!(insert_plan.budget(), primer_plan::AdmissionBudget::Desktop);

        let encoded = insert_plan.encode_plan_bytes();
        assert!(encoded.is_ok(), "encode desktop plan failed: {encoded:?}");
        let Ok(bytes) = encoded else {
            return;
        };

        // Mobile limits reject > MAX_PROPS, while desktop limits roundtrip identically.
        assert!(
            LoweredInsertPlan::from_plan_bytes(
                &bytes,
                root,
                vec![el],
                comp_map.clone(),
                PlanLimits::mobile(),
            )
            .is_err()
        );
        let roundtripped = LoweredInsertPlan::from_plan_bytes(
            &bytes,
            root,
            vec![el],
            comp_map,
            PlanLimits::desktop(),
        );
        assert_eq!(roundtripped, Ok(insert_plan));
    }
}
