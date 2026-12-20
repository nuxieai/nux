//! Shared single-element lowering data types and backend trait.
//!
//! `primer-compile` implements [`ElementLowering`] on its full in-process
//! `Lowering` handle; browser builds without `primer-compile` can still
//! inspect baseline rows ([`ElementObjectRow::from_plan`]) and install
//! worker-computed deltas via [`PrecomputedLowering`].

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use primer_plan::{ComponentId, ElementId, ObjectId, Plan};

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

/// Precomputed single-element lowering table supplied via JSON (e.g. from the
/// lazy `primer-compiler-wasm` Web Worker) so `NuxScene` can apply live edits
/// without linking `primer-compile` in-process.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrecomputedLowering {
    pub looks: BTreeMap<(ElementKey, String, String), LoweredElementRows>,
    pub removed_looks: BTreeMap<(ElementKey, String), LoweredElementRows>,
    pub words: BTreeMap<(ElementKey, String), LoweredElementRows>,
    pub inserts: BTreeMap<(ComponentId, Option<u32>, String), Vec<Vec<ElementObjectRow>>>,
}

impl PrecomputedLowering {
    pub fn is_empty(&self) -> bool {
        self.looks.is_empty()
            && self.removed_looks.is_empty()
            && self.words.is_empty()
            && self.inserts.is_empty()
    }

    /// Merges another precomputed delta batch into `self`, with newer entries
    /// winning for the same key.
    pub fn merge(&mut self, other: Self) {
        self.looks.extend(other.looks);
        self.removed_looks.extend(other.removed_looks);
        self.words.extend(other.words);
        self.inserts.extend(other.inserts);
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
        self.inserts
            .get(&(component, parent_element, source.to_owned()))
            .cloned()
            .ok_or_else(|| {
                format!(
                    "precomputed lowering has no insert entry for {:?} under {parent_element:?}",
                    component
                )
            })
    }

    fn new_element_plan(
        &self,
        component: ComponentId,
        parent_element: Option<u32>,
        _source: &str,
    ) -> Result<LoweredInsertPlan, String> {
        Err(format!(
            "precomputed lowering does not synthesize dynamic insert plans for {:?} under {parent_element:?}",
            component
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precomputed_lowering_dispatches_and_merges_entries() {
        let key = ElementKey { component: ComponentId(0), element: 1 };
        let row = ElementObjectRow {
            kind: 42,
            parent: None,
            constants: vec![ConstantRow { property: 7, value: EngineValue::Number(0.5) }],
            object: None,
        };
        let mut lowering = PrecomputedLowering::default();
        assert!(lowering.is_empty());

        let mut delta = PrecomputedLowering::default();
        delta.looks.insert((key, "opacity".to_owned(), "0.5".to_owned()), vec![(key, vec![row.clone()])]);
        delta.removed_looks.insert((key, "opacity".to_owned()), vec![(key, Vec::new())]);
        delta.words.insert((key, "Hi".to_owned()), vec![(key, vec![row.clone()])]);
        delta.inserts.insert((ComponentId(0), Some(0), "text \"Hi\"".to_owned()), vec![vec![row.clone()]]);
        lowering.merge(delta);
        assert!(!lowering.is_empty());

        let trait_obj: Arc<dyn ElementLowering> = Arc::new(lowering);
        assert_eq!(trait_obj.with_look(key, "opacity", "0.5"), Ok(vec![(key, vec![row.clone()])]));
        assert_eq!(trait_obj.without_look(key, "opacity"), Ok(vec![(key, Vec::new())]));
        assert_eq!(trait_obj.with_words(key, "Hi"), Ok(vec![(key, vec![row.clone()])]));
        assert_eq!(trait_obj.new_element(ComponentId(0), Some(0), "text \"Hi\""), Ok(vec![vec![row]]));
        assert!(trait_obj.with_look(key, "opacity", "1").is_err());
        assert!(trait_obj.new_element_plan(ComponentId(0), Some(0), "text \"Hi\"").is_err());
    }
}
