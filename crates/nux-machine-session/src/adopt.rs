//! Live plan adoption for [`crate::Session::adopt`] (Goal 2 Ask M1).
//!
//! Adopting a new build onto a running session keeps the live record (root
//! state, stack, tasks, sends, reads, mutations, known facts) and every live
//! component instance's state and props whenever the new plan is structurally
//! compatible, pairs live elements from the old plan to the new plan by the
//! caller's `(old, new)` [`ElementKey`] pairs, and emits minimal scene writes
//! (`Drop`, `Create`, `MoveId`, `SetId`) that preserve the engine object IDs of
//! paired elements.
//!
//! When an edit adds, deletes, or reorders elements so live engine object IDs
//! are no longer contiguous in `new_plan`'s emit order, each native page keeps
//! a flat bijection ([`IdRemap`]) between `nux_machine`'s contiguous view IDs
//! and the engine's actual live object IDs. Future machine writes translate
//! `machine -> engine` at the session boundary and incoming engine reports
//! translate `engine -> machine`, while future fresh allocations start above
//! both spaces and stay identity-mapped.
//!
//! Adoption is atomic: every compatibility check, record reload, view settle,
//! reactive re-evaluation step, and scene operation lowering runs on fresh
//! local values before anything on [`crate::Session`] is mutated. If anything
//! is incompatible, [`Session::adopt`] returns `Err(AdoptRefused)` and leaves
//! the running session completely untouched on its previous plan.

use core::fmt;
use std::collections::VecDeque;

use nux_machine::{
    CommandValue, ComponentView, Counts, DropExit, Effect, Environment, Event, EventKind, Held as MachineHeld, HeldAnswer,
    HeldExposure, InstanceView, Key, Known, LiveMotion, Marks, MutationRecord, Nested, ObjectRef, OnStack, Place, Presented,
    ReadRecord, Record, RecordId, RowItem, Saved, Sent, Shown as MachineShown, Side, Step, TaskRecord, View, Write,
    component_initial_slots_and_props, find_for_row, follow_component_view, for_region_rows, nested_placement_props_compact,
    region_target_arm, route_prop_values, settle, step,
};
use primer_plan::compact_map::{CompactMap, CompactSet, EncodedKey, EncodedMap, EncodedSet, SortedVecMap};
use primer_plan::{
    ArmId, BindingId, ComponentId, ConstantRow, ElementAt, ElementId, ElementObjectId, EngineValue, EntryId, ExitAnimationId,
    ExternId, FactId, FollowId, FollowPartId, FollowRef, MotionId, MotionPartId, MotionTarget, MutationId, Number, ObjectId, On,
    Plan, PropType, ReadId, RegionId, RegionKind, ResourceId, RouteId, RowId, SceneAsset, Seat, SiteConstantRow, SlotId,
    StackRouteId, Tables, TaskId, TypeId, TypeKind, Value, When,
};
use nux_scene_driver::{Operation, SceneTarget, surface_operations, surface_row_operations_with_roots};

use crate::session::{Session, native_page, on_stack, overlay_root_ids_in_engine_space, overlay_row_z};

/// Maximum recursion depth for structural type compatibility checks.
const MAX_TYPE_DEPTH: usize = 64;

/// An element of a component's view, identified by its plan [`ComponentId`] and
/// its 0-based position among that component's elements in view order (matching
/// `primer_compile::map::ElementKey` and [`primer_plan::Tables::elements_of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ElementKey {
    pub component: ComponentId,
    pub element: u32,
}

impl From<(ComponentId, u32)> for ElementKey {
    fn from((component, element): (ComponentId, u32)) -> Self {
        Self { component, element }
    }
}

impl From<ElementKey> for (ComponentId, u32) {
    fn from(key: ElementKey) -> Self {
        (key.component, key.element)
    }
}

impl EncodedKey for ElementKey {
    type Raw = u64;

    #[inline]
    fn to_raw(self) -> u64 {
        u64::from(self.component.0).wrapping_shl(32) | u64::from(self.element)
    }

    #[inline]
    fn from_raw(raw: u64) -> Self {
        Self {
            component: ComponentId(raw.wrapping_shr(32) as u32),
            element: raw as u32,
        }
    }
}

/// Why [`Session::adopt`] refused to adopt a new plan onto the running session.
/// When returned, the session remains untouched and playable on its old plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdoptRefused {
    /// The session has already ended in a fault and cannot adopt a new plan.
    SessionEnded,
    /// `pairs` contains out-of-range keys, duplicate old or new keys, or pairs
    /// elements across mismatched components.
    MalformedPairs(String),
    /// The new plan changed surface mode (empty command-built surface vs `.riv`
    /// records) or plan kind incompatibly.
    IncompatibleSurface(String),
    /// A component, route, or entry that is live in the running session was
    /// removed from the new plan.
    MissingComponent(String),
    /// A root slot, component state slot, prop, router/stack entry, mutation,
    /// read, task, or known item changed incompatibly so the existing record or
    /// live view no longer fits the new plan.
    IncompatibleState(String),
    /// The migrated record or view could not settle, step, or lower cleanly
    /// against the new plan.
    MachineRejected(String),
}

impl fmt::Display for AdoptRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AdoptRefused::SessionEnded => write!(f, "session has already ended in a fault"),
            AdoptRefused::MalformedPairs(msg) => write!(f, "malformed element pairs: {msg}"),
            AdoptRefused::IncompatibleSurface(msg) => write!(f, "incompatible surface: {msg}"),
            AdoptRefused::MissingComponent(msg) => write!(f, "missing live component or route: {msg}"),
            AdoptRefused::IncompatibleState(msg) => write!(f, "incompatible state or prop layout: {msg}"),
            AdoptRefused::MachineRejected(msg) => write!(f, "new plan rejected migrated state: {msg}"),
        }
    }
}

impl std::error::Error for AdoptRefused {}

/// Result of adopting a standalone component view onto a new plan via
/// [`adopt_component_view`].
#[derive(Clone, Debug)]
pub struct AdoptedComponentView {
    pub view: ComponentView,
    pub nested: Vec<Nested>,
    pub remap: IdRemap,
    pub next_engine_id: u64,
    pub operations: Vec<Operation>,
}

/// How [`adopt_component_view`] migrates component state slots and props.
#[derive(Clone, Copy, Debug)]
pub enum SlotAdoptionPolicy<'a> {
    /// Interactive session (`Session::adopt`): preserve existing slot & prop values by name.
    PreserveLive,
    /// At-rest canvas board (`NuxScene`): reevaluate all non-overridden state initializers
    /// and prop defaults from `new_plan` so editing `state title = "Old"` -> `"New"`
    /// matches a fresh install, preserving only slots explicitly set in `overridden_own`.
    ReevaluateAtRest { overridden_own: &'a [(u32, Value)] },
}

/// Bijection between `nux_machine`'s contiguous view IDs (`machine_id`) and the
/// engine's actual live object IDs (`engine_id`) for one native page or board.
///
/// IDs absent from the map pass through unchanged (`id -> id`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdRemap {
    machine_to_engine: CompactMap<u64, u64>,
    engine_to_machine: CompactMap<u64, u64>,
}

impl IdRemap {
    /// The identity bijection (`id -> id` for every object ID).
    pub fn identity() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.machine_to_engine.is_empty()
    }

    pub(crate) fn insert(&mut self, machine: u64, engine: u64) -> Result<(), AdoptRefused> {
        if machine == engine {
            return Ok(());
        }
        if let Some(&prev_engine) = self.machine_to_engine.get(&machine)
            && prev_engine != engine
        {
            return Err(AdoptRefused::MachineRejected(format!(
                "non-bijective ID remap: machine id {machine} mapped to both {prev_engine} and {engine}"
            )));
        }
        if let Some(&prev_machine) = self.engine_to_machine.get(&engine)
            && prev_machine != machine
        {
            return Err(AdoptRefused::MachineRejected(format!(
                "non-bijective ID remap: engine id {engine} mapped from both {prev_machine} and {machine}"
            )));
        }
        self.machine_to_engine.insert(machine, engine);
        self.engine_to_machine.insert(engine, machine);
        Ok(())
    }

    pub fn is_bijective(&self) -> bool {
        self.machine_to_engine.len() == self.engine_to_machine.len()
            && self
                .machine_to_engine
                .iter()
                .all(|(&m, &e)| self.engine_to_machine.get(&e) == Some(&m))
    }

    pub fn to_engine(&self, machine: u64) -> u64 {
        self.machine_to_engine.get(&machine).copied().unwrap_or(machine)
    }

    pub fn to_machine(&self, engine: u64) -> u64 {
        self.engine_to_machine.get(&engine).copied().unwrap_or(engine)
    }

    pub fn max_engine_id(&self) -> u64 {
        self.engine_to_machine.keys().next_back().copied().unwrap_or(0)
    }

    pub fn max_machine_id(&self) -> u64 {
        self.machine_to_engine.keys().next_back().copied().unwrap_or(0)
    }

    /// Iterate over all non-identity `(machine_id, engine_id)` pairs in
    /// ascending `machine_id` order.
    pub fn entries(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.machine_to_engine.iter().map(|(&m, &e)| (m, e))
    }

    pub(crate) fn translate_target_to_engine(&self, target: SceneTarget) -> SceneTarget {
        match target {
            SceneTarget::Loaded(id) => SceneTarget::Loaded(id),
            SceneTarget::Created(id) => SceneTarget::Created(self.to_engine(id)),
        }
    }

    pub(crate) fn translate_object_ref(&self, r: ObjectRef) -> ObjectRef {
        match r {
            ObjectRef::File(obj) => ObjectRef::File(obj),
            ObjectRef::Id(id) => ObjectRef::Id(self.to_engine(id)),
        }
    }

    pub(crate) fn translate_command_value(&self, value: &CommandValue) -> CommandValue {
        match value {
            CommandValue::Id(id) => CommandValue::Id(self.to_engine(*id)),
            other => other.clone(),
        }
    }

    pub(crate) fn translate_write_to_engine(&self, write: &Write) -> Write {
        if self.is_empty() {
            return write.clone();
        }
        match write {
            Write::Hide { .. }
            | Write::Reset { .. }
            | Write::Remove { .. }
            | Write::Mount { .. }
            | Write::Move { .. }
            | Write::Show { .. }
            | Write::Set { .. }
            | Write::Input { .. }
            | Write::Fire { .. } => write.clone(),
            Write::Drop { at, id, exit } => Write::Drop {
                at: at.clone(),
                id: self.to_engine(*id),
                exit: exit.as_ref().map(|e| nux_machine::DropExit {
                    definition: self.to_engine(e.definition),
                    targets: e.targets.iter().map(|t| self.to_engine(*t)).collect(),
                }),
            },
            Write::Create { at, id, kind, parent, after } => Write::Create {
                at: at.clone(),
                id: self.to_engine(*id),
                kind: *kind,
                parent: parent.map(|p| self.translate_object_ref(p)),
                after: after.map(|a| self.translate_object_ref(a)),
            },
            Write::MoveId { at, id, parent, after } => Write::MoveId {
                at: at.clone(),
                id: self.to_engine(*id),
                parent: self.translate_object_ref(*parent),
                after: after.map(|a| self.translate_object_ref(a)),
            },
            Write::SetId { at, id, property, value } => Write::SetId {
                at: at.clone(),
                id: self.to_engine(*id),
                property: *property,
                value: self.translate_command_value(value),
            },
            Write::Play { at, motion, definition, targets } => Write::Play {
                at: at.clone(),
                motion: self.to_engine(*motion),
                definition: self.to_engine(*definition),
                targets: targets.iter().map(|t| t.map(|r| self.translate_object_ref(r))).collect(),
            },
            Write::PlayFollow { at, motion, definition, targets, source } => Write::PlayFollow {
                at: at.clone(),
                motion: self.to_engine(*motion),
                definition: self.to_engine(*definition),
                targets: targets.iter().map(|r| self.translate_object_ref(*r)).collect(),
                source: source.map(|r| self.translate_object_ref(r)),
            },
            Write::Bind { at, motion, slot, object } => Write::Bind {
                at: at.clone(),
                motion: self.to_engine(*motion),
                slot: *slot,
                object: self.translate_object_ref(*object),
            },
            Write::BindSource { at, motion, source } => Write::BindSource {
                at: at.clone(),
                motion: self.to_engine(*motion),
                source: source.map(|r| self.translate_object_ref(r)),
            },
            Write::MotionInput { at, motion, input, value } => Write::MotionInput {
                at: at.clone(),
                motion: self.to_engine(*motion),
                input: self.to_engine(*input),
                value: self.translate_command_value(value),
            },
            Write::MotionFire { at, motion, input } => Write::MotionFire {
                at: at.clone(),
                motion: self.to_engine(*motion),
                input: self.to_engine(*input),
            },
            Write::End { at, motion } => Write::End {
                at: at.clone(),
                motion: self.to_engine(*motion),
            },
            Write::Sleep { at, root, asleep, motions } => Write::Sleep {
                at: at.clone(),
                root: self.translate_object_ref(*root),
                asleep: *asleep,
                motions: motions.iter().map(|m| self.to_engine(*m)).collect(),
            },
            Write::FireId { at, id, trigger } => Write::FireId {
                at: at.clone(),
                id: self.to_engine(*id),
                trigger: *trigger,
            },
        }
    }

    pub(crate) fn translate_writes_to_engine(&self, writes: &[Write]) -> Vec<Write> {
        if self.is_empty() {
            return writes.to_vec();
        }
        writes.iter().map(|w| self.translate_write_to_engine(w)).collect()
    }

    /// Translate every `Reference::Id` / command ID inside encoded `NXCB` v1
    /// command buffers produced directly from `View` (e.g. teardown/sleep/opacity
    /// helpers).
    pub(crate) fn translate_operations_to_engine(&self, mut ops: Vec<Operation>) -> Vec<Operation> {
        if self.is_empty() {
            return ops;
        }
        for op in &mut ops {
            match op {
                Operation::Commands { buffer, .. } => self.rewrite_nxcb_buffer(buffer),
                Operation::SetCreated { id, .. } => {
                    *id = self.to_engine(*id);
                }
                _ => {}
            }
        }
        ops
    }

    fn rewrite_nxcb_buffer(&self, buffer: &mut [u8]) {
        const HEADER_LEN: usize = 24;
        const MAGIC: [u8; 4] = *b"NXCB";
        const REF_ID: u32 = 2;
        const VALUE_KIND_OBJECT: u8 = 7;

        let Some(header) = buffer.get(..HEADER_LEN) else { return };
        if header.get(0..4) != Some(MAGIC.as_slice()) {
            return;
        }
        let Some(total_bytes) = header.get(8..16).and_then(|s| <[u8; 8]>::try_from(s).ok()) else {
            return;
        };
        let Ok(total) = usize::try_from(u64::from_le_bytes(total_bytes)) else {
            return;
        };
        if total < HEADER_LEN || total > buffer.len() {
            return;
        }

        let rewrite_u64 = |buf: &mut [u8], pos: usize| {
            if let Some(slice) = buf.get_mut(pos..pos.saturating_add(8))
                && let Ok(bytes) = <[u8; 8]>::try_from(&*slice)
            {
                let old = u64::from_le_bytes(bytes);
                let new = self.to_engine(old);
                if new != old {
                    slice.copy_from_slice(&new.to_le_bytes());
                }
            }
        };
        let rewrite_ref = |buf: &mut [u8], pos: usize| {
            let kind = buf
                .get(pos..pos.saturating_add(4))
                .and_then(|s| <[u8; 4]>::try_from(s).ok())
                .map(u32::from_le_bytes);
            if kind == Some(REF_ID) {
                rewrite_u64(buf, pos.saturating_add(4));
            }
        };
        let read_u32 = |buf: &[u8], pos: usize| -> Option<u32> {
            buf.get(pos..pos.saturating_add(4))
                .and_then(|s| <[u8; 4]>::try_from(s).ok())
                .map(u32::from_le_bytes)
        };

        let mut offset = HEADER_LEN;
        while offset < total {
            let Some(tag_bytes) = buffer.get(offset..offset.saturating_add(2)).and_then(|s| <[u8; 2]>::try_from(s).ok()) else {
                break;
            };
            let Some(len_bytes) = buffer.get(offset.saturating_add(4)..offset.saturating_add(8)).and_then(|s| <[u8; 4]>::try_from(s).ok()) else {
                break;
            };
            let tag = u16::from_le_bytes(tag_bytes);
            let len = u32::from_le_bytes(len_bytes) as usize;
            if len < 8 || offset.saturating_add(len) > total {
                break;
            }
            let rec_end = offset.saturating_add(len);
            match tag {
                1 => {
                    // TAG_CREATE: id(8) @ +8, kind+pad(4) @ +16, parent(12) @ +20, after(12) @ +32
                    if len >= 44 {
                        rewrite_u64(buffer, offset.saturating_add(8));
                        rewrite_ref(buffer, offset.saturating_add(20));
                        rewrite_ref(buffer, offset.saturating_add(32));
                    }
                }
                2 => {
                    // TAG_SET: object(12) @ +8, prop(2) @ +20, kind(1) @ +22, value @ +24
                    if len >= 24 {
                        rewrite_ref(buffer, offset.saturating_add(8));
                        if buffer.get(offset.saturating_add(22)).copied() == Some(VALUE_KIND_OBJECT) && len >= 36 {
                            rewrite_ref(buffer, offset.saturating_add(24));
                        }
                    }
                }
                3 => {
                    // TAG_DROP: element(12) @ +8; optional exit: def(12) @ +20, count(4) @ +32, targets @ +36
                    if len >= 20 {
                        rewrite_ref(buffer, offset.saturating_add(8));
                        if len >= 36 {
                            rewrite_ref(buffer, offset.saturating_add(20));
                            if let Some(count) = read_u32(buffer, offset.saturating_add(32)) {
                                let mut p = offset.saturating_add(36);
                                for _ in 0..count {
                                    if p.saturating_add(12) > rec_end {
                                        break;
                                    }
                                    rewrite_ref(buffer, p);
                                    p = p.saturating_add(12);
                                }
                            }
                        }
                    }
                }
                4 => {
                    // TAG_MOVE: id(12) @ +8, parent(12) @ +20, after(12) @ +32
                    if len >= 44 {
                        rewrite_ref(buffer, offset.saturating_add(8));
                        rewrite_ref(buffer, offset.saturating_add(20));
                        rewrite_ref(buffer, offset.saturating_add(32));
                    }
                }
                5 => {
                    // TAG_PLAY: motion(8) @ +8, def(12) @ +16, count(4) @ +28, targets @ +32
                    if len >= 32 {
                        rewrite_u64(buffer, offset.saturating_add(8));
                        rewrite_ref(buffer, offset.saturating_add(16));
                        if let Some(count) = read_u32(buffer, offset.saturating_add(28)) {
                            let mut p = offset.saturating_add(32);
                            for _ in 0..count {
                                if p.saturating_add(12) > rec_end {
                                    break;
                                }
                                rewrite_ref(buffer, p);
                                p = p.saturating_add(12);
                            }
                        }
                    }
                }
                6 => {
                    // TAG_END: motion(8) @ +8
                    if len >= 16 {
                        rewrite_u64(buffer, offset.saturating_add(8));
                    }
                }
                7 => {
                    // TAG_PLAY_FOLLOW: motion(8) @ +8, source(12) @ +16, def(12) @ +28, count(4) @ +40, targets @ +44
                    if len >= 44 {
                        rewrite_u64(buffer, offset.saturating_add(8));
                        rewrite_ref(buffer, offset.saturating_add(16));
                        rewrite_ref(buffer, offset.saturating_add(28));
                        if let Some(count) = read_u32(buffer, offset.saturating_add(40)) {
                            let mut p = offset.saturating_add(44);
                            for _ in 0..count {
                                if p.saturating_add(12) > rec_end {
                                    break;
                                }
                                rewrite_ref(buffer, p);
                                p = p.saturating_add(12);
                            }
                        }
                    }
                }
                8 => {
                    // TAG_BIND_SOURCE: motion(8) @ +8, source(12) @ +16
                    if len >= 28 {
                        rewrite_u64(buffer, offset.saturating_add(8));
                        rewrite_ref(buffer, offset.saturating_add(16));
                    }
                }
                9 => {
                    // TAG_BIND: motion(8) @ +8, slot(4) @ +16, object(12) @ +20
                    if len >= 32 {
                        rewrite_u64(buffer, offset.saturating_add(8));
                        rewrite_ref(buffer, offset.saturating_add(20));
                    }
                }
                10 => {
                    // TAG_INPUT: motion(8) @ +8, input(8) @ +16, kind(1)+pad(3) @ +24, value @ +28
                    if len >= 28 {
                        rewrite_u64(buffer, offset.saturating_add(8));
                        rewrite_u64(buffer, offset.saturating_add(16));
                        if buffer.get(offset.saturating_add(24)).copied() == Some(VALUE_KIND_OBJECT) && len >= 40 {
                            rewrite_ref(buffer, offset.saturating_add(28));
                        }
                    }
                }
                11 => {
                    // TAG_FIRE: motion(8) @ +8, input(8) @ +16
                    if len >= 24 {
                        rewrite_u64(buffer, offset.saturating_add(8));
                        rewrite_u64(buffer, offset.saturating_add(16));
                    }
                }
                12 => {
                    // TAG_SLEEP: asleep(4) @ +8, count(4) @ +12, ids @ +16
                    if len >= 16
                        && let Some(count) = read_u32(buffer, offset.saturating_add(12))
                    {
                        let mut p = offset.saturating_add(16);
                        for _ in 0..count {
                            if p.saturating_add(12) > rec_end {
                                break;
                            }
                            rewrite_ref(buffer, p);
                            p = p.saturating_add(12);
                        }
                    }
                }
                13 => {
                    // TAG_BEGIN_FLIGHTS: count(4) @ +8, 7 refs (84 bytes) per flight @ +12
                    if len >= 12
                        && let Some(count) = read_u32(buffer, offset.saturating_add(8))
                    {
                        let mut p = offset.saturating_add(12);
                        for _ in 0..count {
                            if p.saturating_add(84) > rec_end {
                                break;
                            }
                            for r in 0..7usize {
                                rewrite_ref(buffer, p.saturating_add(r.saturating_mul(12)));
                            }
                            p = p.saturating_add(84);
                        }
                    }
                }
                _ => {}
            }
            offset = rec_end;
        }
    }
}

/// Validated mapping between old and new `ElementId`s.
struct PairIndex {
    old_to_new: EncodedMap<ElementId, ElementId>,
}

fn element_id_of_key(t: &Tables, key: ElementKey) -> Option<ElementId> {
    if t.components.get(key.component.index()).is_none() {
        return None;
    }
    let first = t.elements.partition_point(|e| e.component < key.component);
    let end = t.elements.partition_point(|e| e.component <= key.component);
    let count = end.checked_sub(first)?;
    let offset = usize::try_from(key.element).ok()?;
    if offset >= count {
        return None;
    }
    let idx = first.checked_add(offset)?;
    u32::try_from(idx).ok().map(ElementId)
}

fn validate_pairs(old_t: &Tables, new_t: &Tables, pairs: &[(ElementKey, ElementKey)]) -> Result<PairIndex, AdoptRefused> {
    let mut seen_old: EncodedSet<ElementKey> = EncodedSet::new();
    let mut seen_new: EncodedSet<ElementKey> = EncodedSet::new();
    let mut old_to_new: EncodedMap<ElementId, ElementId> = EncodedMap::new();
    for &(old_key, new_key) in pairs {
        if !seen_old.insert(old_key) {
            return Err(AdoptRefused::MalformedPairs(format!(
                "duplicate old element key ({}, {})",
                old_key.component.0, old_key.element
            )));
        }
        if !seen_new.insert(new_key) {
            return Err(AdoptRefused::MalformedPairs(format!(
                "duplicate new element key ({}, {})",
                new_key.component.0, new_key.element
            )));
        }
        let old_el = element_id_of_key(old_t, old_key).ok_or_else(|| {
            AdoptRefused::MalformedPairs(format!(
                "old element key ({}, {}) out of range",
                old_key.component.0, old_key.element
            ))
        })?;
        let new_el = element_id_of_key(new_t, new_key).ok_or_else(|| {
            AdoptRefused::MalformedPairs(format!(
                "new element key ({}, {}) out of range",
                new_key.component.0, new_key.element
            ))
        })?;
        let old_name = old_t
            .components
            .get(old_key.component.index())
            .and_then(|c| old_t.string(c.name));
        let new_name = new_t
            .components
            .get(new_key.component.index())
            .and_then(|c| new_t.string(c.name));
        if old_name.is_none() || old_name != new_name {
            return Err(AdoptRefused::MalformedPairs(format!(
                "paired elements belong to different components ({:?} vs {:?})",
                old_name, new_name
            )));
        }
        old_to_new.insert(old_el, new_el);
    }
    Ok(PairIndex { old_to_new })
}

/// Whether `old_ty` in `old_t` is structurally compatible with `new_ty` in
/// `new_t` so existing runtime values retain their meaning and layout.
fn types_compatible(old_t: &Tables, old_ty: TypeId, new_t: &Tables, new_ty: TypeId, depth: usize) -> bool {
    if depth > MAX_TYPE_DEPTH {
        return false;
    }
    let (Some(old_kind), Some(new_kind)) = (old_t.type_kind(old_ty), new_t.type_kind(new_ty)) else {
        return false;
    };
    match (old_kind, new_kind) {
        (TypeKind::Number, TypeKind::Number)
        | (TypeKind::Boolean, TypeKind::Boolean)
        | (TypeKind::Text, TypeKind::Text)
        | (TypeKind::Duration, TypeKind::Duration)
        | (TypeKind::Moment, TypeKind::Moment) => true,
        (TypeKind::Optional(a), TypeKind::Optional(b)) | (TypeKind::List(a), TypeKind::List(b)) => {
            types_compatible(old_t, *a, new_t, *b, depth.saturating_add(1))
        }
        (TypeKind::Enum { values: old_vals }, TypeKind::Enum { values: new_vals }) => {
            let new_names: SortedVecMap<&str, u32> = SortedVecMap::from_unsorted_vec(
                new_vals
                    .iter()
                    .filter_map(|id| new_t.enum_values.get(id.index()).and_then(|r| new_t.string(r.name)))
                    .map(|name| (name, 0u32))
                    .collect(),
            );
            old_vals.iter().all(|id| {
                old_t
                    .enum_values
                    .get(id.index())
                    .and_then(|r| old_t.string(r.name))
                    .is_some_and(|name| new_names.contains_key(name))
            })
        }
        (TypeKind::Shape { .. }, TypeKind::Shape { .. }) => {
            let (Some(old_fields), Some(new_fields)) = (old_t.fields_of(old_ty), new_t.fields_of(new_ty)) else {
                return false;
            };
            if old_fields.len() != new_fields.len() {
                return false;
            }
            old_fields.iter().zip(new_fields).all(|(of, nf)| {
                old_t.string(of.name) == new_t.string(nf.name)
                    && types_compatible(old_t, of.ty, new_t, nf.ty, depth.saturating_add(1))
            })
        }
        (TypeKind::Map { key: ok, value: ov }, TypeKind::Map { key: nk, value: nv }) => {
            let (Some(old_keys), Some(new_keys)) = (old_t.map_keys(*ok), new_t.map_keys(*nk)) else {
                return false;
            };
            old_keys == new_keys && types_compatible(old_t, *ov, new_t, *nv, depth.saturating_add(1))
        }
        (TypeKind::TaggedEnum { .. }, TypeKind::TaggedEnum { .. }) => {
            let Some(old_variants) = old_t.variants_of(old_ty) else {
                return false;
            };
            old_variants.iter().all(|ov| {
                let Some(vname) = old_t.string(ov.name) else {
                    return false;
                };
                let Some((_, nv)) = new_t.find_variant(new_ty, vname) else {
                    return false;
                };
                let (Some(of), Some(nf)) = (
                    old_t.variant_fields_range(ov.fields),
                    new_t.variant_fields_range(nv.fields),
                ) else {
                    return false;
                };
                of.len() == nf.len()
                    && of.iter().zip(nf).all(|(old_f, new_f)| {
                        old_t.string(old_f.name) == new_t.string(new_f.name)
                            && types_compatible(old_t, old_f.ty, new_t, new_f.ty, depth.saturating_add(1))
                    })
            })
        }
        _ => false,
    }
}

/// Typed view over a single shared `SortedVecMap<&'a str, u32>` monomorphization,
/// eliminating `BTreeMap<&str, u32>` and avoiding per-ID `SortedVecMap` copies.
struct NameMap<'a, Id> {
    inner: SortedVecMap<&'a str, u32>,
    _id: core::marker::PhantomData<Id>,
}

impl<'a, Id: RowId> NameMap<'a, Id> {
    fn from_rows<T>(rows: &'a [T], name_of: impl Fn(&T) -> Option<&'a str>) -> Self {
        let mut entries = Vec::with_capacity(rows.len());
        for (i, row) in rows.iter().enumerate() {
            if let (Some(name), Ok(idx)) = (name_of(row), u32::try_from(i)) {
                entries.push((name, idx));
            }
        }
        Self {
            inner: SortedVecMap::from_unsorted_vec(entries),
            _id: core::marker::PhantomData,
        }
    }

    #[inline]
    fn get(&self, name: &str) -> Option<Id> {
        self.inner.get(name).copied().map(Id::from_number)
    }

    #[inline]
    fn contains_key(&self, name: &str) -> bool {
        self.inner.contains_key(name)
    }
}

/// Name-indexed lookup tables into `new_plan` for migration.
struct NewIndex<'a> {
    t: &'a Tables,
    components: NameMap<'a, ComponentId>,
    slots: NameMap<'a, SlotId>,
    routes: NameMap<'a, RouteId>,
    stack_routes: NameMap<'a, StackRouteId>,
    mutations: NameMap<'a, MutationId>,
    reads: NameMap<'a, ReadId>,
    tasks: NameMap<'a, TaskId>,
    externs: NameMap<'a, ExternId>,
    resources: NameMap<'a, ResourceId>,
    facts: NameMap<'a, FactId>,
}

impl<'a> NewIndex<'a> {
    fn build(t: &'a Tables) -> Self {
        Self {
            t,
            components: NameMap::from_rows(&t.components, |r| t.string(r.name)),
            slots: NameMap::from_rows(&t.slots, |r| t.string(r.name)),
            routes: NameMap::from_rows(&t.routes, |r| t.string(r.name)),
            stack_routes: NameMap::from_rows(&t.stack_routes, |r| t.string(r.name)),
            mutations: NameMap::from_rows(&t.mutations, |r| t.string(r.name)),
            reads: NameMap::from_rows(&t.reads, |r| t.string(r.name)),
            tasks: NameMap::from_rows(&t.tasks, |r| t.string(r.name)),
            externs: NameMap::from_rows(&t.externs, |r| t.string(r.name)),
            resources: NameMap::from_rows(&t.resources, |r| t.string(r.name)),
            facts: NameMap::from_rows(&t.facts, |r| t.string(r.name)),
        }
    }
}

fn entry_key<'a>(t: &'a Tables, entry: EntryId) -> Option<(u8, Option<&'a str>)> {
    let row = t.entries.get(entry.index())?;
    match row.on {
        On::Event(name) => Some((0, t.string(name))),
        On::Becomes(fact) => Some((1, t.facts.get(fact.index()).and_then(|r| t.string(r.name)))),
        On::BecomesNot(fact) => Some((2, t.facts.get(fact.index()).and_then(|r| t.string(r.name)))),
        On::Api => Some((3, None)),
        On::Rest(Some(task)) => Some((4, t.tasks.get(task.index()).and_then(|r| t.string(r.name)))),
        On::Rest(None) => Some((5, None)),
    }
}

fn map_entry_id(old_t: &Tables, new_t: &Tables, old_entry: EntryId) -> Option<EntryId> {
    let want = entry_key(old_t, old_entry)?;
    for (i, _) in new_t.entries.iter().enumerate() {
        let id = EntryId(u32::try_from(i).ok()?);
        if entry_key(new_t, id) == Some(want) {
            return Some(id);
        }
    }
    None
}

fn remap_router_entry_value(
    old_t: &Tables,
    new_idx: &NewIndex<'_>,
    entry_val: &Value,
    require_same_component: bool,
) -> Result<Value, AdoptRefused> {
    let Value::Record(fields) = entry_val else {
        return Err(AdoptRefused::IncompatibleState("router entry is not a record".to_owned()));
    };
    let [id_val, Value::Number(route_num), Value::List(params), Value::Text(query)] = fields.as_slice() else {
        return Err(AdoptRefused::IncompatibleState("router entry has unexpected shape".to_owned()));
    };
    let route_f = route_num.get();
    if route_f < 0.0 || route_f.fract() != 0.0 || route_f > f64::from(u32::MAX) {
        return Err(AdoptRefused::IncompatibleState("router entry route index out of range".to_owned()));
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let old_route = StackRouteId(route_f as u32);
    let old_row = old_t
        .stack_routes
        .get(old_route.index())
        .ok_or_else(|| AdoptRefused::IncompatibleState("old stack route missing".to_owned()))?;
    let route_name = old_t
        .string(old_row.name)
        .ok_or_else(|| AdoptRefused::IncompatibleState("old stack route unnamed".to_owned()))?;
    let new_route = new_idx
        .stack_routes
        .get(route_name)
        .ok_or_else(|| AdoptRefused::MissingComponent(format!("route `{route_name}` removed from new plan")))?;
    let new_row = new_idx
        .t
        .stack_routes
        .get(new_route.index())
        .ok_or_else(|| AdoptRefused::MissingComponent(format!("route `{route_name}` missing in new plan")))?;
    if usize::try_from(new_row.params.len).ok() != Some(params.len()) {
        return Err(AdoptRefused::IncompatibleState(format!(
            "route `{route_name}` parameter count changed"
        )));
    }
    if require_same_component {
        let old_comp_name = old_t.components.get(old_row.component.index()).and_then(|c| old_t.string(c.name));
        let new_comp_name = new_idx
            .t
            .components
            .get(new_row.component.index())
            .and_then(|c| new_idx.t.string(c.name));
        if old_comp_name.is_none() || old_comp_name != new_comp_name {
            return Err(AdoptRefused::MissingComponent(format!(
                "component for live route `{route_name}` changed or was removed"
            )));
        }
    }
    Ok(Value::Record(vec![
        id_val.clone(),
        Value::Number(Number::saturate(f64::from(new_route.0))),
        Value::List(params.clone()),
        Value::Text(query.clone()),
    ]))
}

fn remap_router_slot_value(old_t: &Tables, new_idx: &NewIndex<'_>, val: &Value) -> Result<Value, AdoptRefused> {
    let Value::Record(fields) = val else {
        return Err(AdoptRefused::IncompatibleState("router slot is not a record".to_owned()));
    };
    let [Value::List(entries), next] = fields.as_slice() else {
        return Err(AdoptRefused::IncompatibleState("router slot has unexpected shape".to_owned()));
    };
    let mut mapped_entries = Vec::with_capacity(entries.len());
    for entry in entries {
        mapped_entries.push(remap_router_entry_value(old_t, new_idx, entry, true)?);
    }
    Ok(Value::Record(vec![Value::List(mapped_entries), next.clone()]))
}

fn remap_kept_value(
    old_t: &Tables,
    old_ty: TypeId,
    new_idx: &NewIndex<'_>,
    new_ty: TypeId,
    val: &Value,
    depth: usize,
) -> Result<Value, AdoptRefused> {
    if depth > MAX_TYPE_DEPTH {
        return Err(AdoptRefused::IncompatibleState("value nesting depth exceeded".to_owned()));
    }
    if old_t.entry_type() == Some(old_ty) {
        return remap_router_entry_value(old_t, new_idx, val, false);
    }
    if old_t.location_type() == Some(old_ty) {
        let Value::Record(fields) = val else {
            return Err(AdoptRefused::IncompatibleState("location value is not a record".to_owned()));
        };
        let [Value::Number(route_num), Value::List(params), Value::Text(query)] = fields.as_slice() else {
            return Err(AdoptRefused::IncompatibleState("location value has unexpected shape".to_owned()));
        };
        let route_f = route_num.get();
        if route_f < 0.0 || route_f.fract() != 0.0 || route_f > f64::from(u32::MAX) {
            return Err(AdoptRefused::IncompatibleState("location route index out of range".to_owned()));
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let old_route = StackRouteId(route_f as u32);
        let route_name = old_t
            .stack_routes
            .get(old_route.index())
            .and_then(|r| old_t.string(r.name))
            .ok_or_else(|| AdoptRefused::IncompatibleState("old location route missing".to_owned()))?;
        let new_route = new_idx
            .stack_routes
            .get(route_name)
            .ok_or_else(|| AdoptRefused::MissingComponent(format!("route `{route_name}` removed from new plan")))?;
        return Ok(Value::Record(vec![
            Value::Number(Number::saturate(f64::from(new_route.0))),
            Value::List(params.clone()),
            Value::Text(query.clone()),
        ]));
    }
    let (Some(old_kind), Some(new_kind)) = (old_t.type_kind(old_ty), new_idx.t.type_kind(new_ty)) else {
        return Err(AdoptRefused::IncompatibleState("missing type row".to_owned()));
    };
    match (old_kind, new_kind, val) {
        (TypeKind::Optional(oa), TypeKind::Optional(na), Value::Some(inner)) => Ok(Value::some(remap_kept_value(
            old_t,
            *oa,
            new_idx,
            *na,
            inner,
            depth.saturating_add(1),
        )?)),
        (TypeKind::List(oa), TypeKind::List(na), Value::List(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(remap_kept_value(old_t, *oa, new_idx, *na, item, depth.saturating_add(1))?);
            }
            Ok(Value::List(out))
        }
        (TypeKind::Shape { .. }, TypeKind::Shape { .. }, Value::Record(items)) => {
            let (Some(old_fields), Some(new_fields)) = (old_t.fields_of(old_ty), new_idx.t.fields_of(new_ty)) else {
                return Err(AdoptRefused::IncompatibleState("missing shape fields".to_owned()));
            };
            let mut out = Vec::with_capacity(items.len());
            for ((of, nf), item) in old_fields.iter().zip(new_fields).zip(items) {
                out.push(remap_kept_value(old_t, of.ty, new_idx, nf.ty, item, depth.saturating_add(1))?);
            }
            Ok(Value::Record(out))
        }
        (TypeKind::Map { value: ov, .. }, TypeKind::Map { value: nv, .. }, Value::Record(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(remap_kept_value(old_t, *ov, new_idx, *nv, item, depth.saturating_add(1))?);
            }
            Ok(Value::Record(out))
        }
        (TypeKind::TaggedEnum { .. }, TypeKind::TaggedEnum { .. }, Value::Record(items)) => {
            let Some(Value::Text(tag)) = items.first() else {
                return Err(AdoptRefused::IncompatibleState("missing tagged enum discriminator".to_owned()));
            };
            let (Some((_, ov)), Some((_, nv))) = (old_t.find_variant(old_ty, tag), new_idx.t.find_variant(new_ty, tag)) else {
                return Err(AdoptRefused::IncompatibleState(format!("tagged enum variant `{tag}` not found")));
            };
            let (Some(old_fields), Some(new_fields)) = (
                old_t.variant_fields_range(ov.fields),
                new_idx.t.variant_fields_range(nv.fields),
            ) else {
                return Err(AdoptRefused::IncompatibleState("missing tagged enum variant fields".to_owned()));
            };
            if old_fields.len() != new_fields.len() || old_fields.len().checked_add(1) != Some(items.len()) {
                return Err(AdoptRefused::IncompatibleState("tagged enum payload field count mismatch".to_owned()));
            }
            let mut out = Vec::with_capacity(items.len());
            out.push(Value::Text(tag.clone()));
            for ((of, nf), item) in old_fields.iter().zip(new_fields).zip(items.iter().skip(1)) {
                out.push(remap_kept_value(old_t, of.ty, new_idx, nf.ty, item, depth.saturating_add(1))?);
            }
            Ok(Value::Record(out))
        }
        _ => Ok(val.clone()),
    }
}

fn migrate_known(old_t: &Tables, old_known: &Known, new_idx: &NewIndex<'_>) -> Result<Known, AdoptRefused> {
    let mut new_known = Known::start(new_idx.t)
        .ok_or_else(|| AdoptRefused::MachineRejected("new plan has no starting world".to_owned()))?;
    new_known.here = old_known.here.clone();
    new_known.clear = old_known.clear.clone();
    for (i, old_res) in old_t.resources.iter().enumerate() {
        let Some(name) = old_t.string(old_res.name) else { continue };
        let Some(new_id) = new_idx.resources.get(name) else { continue };
        let Some(new_res) = new_idx.t.resources.get(new_id.index()) else { continue };
        if !types_compatible(old_t, old_res.ty, new_idx.t, new_res.ty, 0) {
            return Err(AdoptRefused::IncompatibleState(format!("resource `{name}` type changed")));
        }
        if let (Some(old_val), Some(slot)) = (old_known.resources.get(i), new_known.resources.get_mut(new_id.index())) {
            *slot = old_val.clone();
        }
    }
    for (i, old_fact) in old_t.facts.iter().enumerate() {
        let Some(name) = old_t.string(old_fact.name) else { continue };
        let Some(new_id) = new_idx.facts.get(name) else { continue };
        let Some(new_fact) = new_idx.t.facts.get(new_id.index()) else { continue };
        if !types_compatible(old_t, old_fact.ty, new_idx.t, new_fact.ty, 0) {
            return Err(AdoptRefused::IncompatibleState(format!("fact `{name}` type changed")));
        }
        if let (Some(old_val), Some(slot)) = (old_known.facts.get(i), new_known.facts.get_mut(new_id.index())) {
            *slot = old_val.clone();
        }
    }
    Ok(new_known)
}

fn migrate_counts(old_t: &Tables, old_counts: &Counts, new_plan: &Plan) -> Counts {
    let new_t = new_plan.tables();
    let mut new_counts = Counts::new(new_plan);
    new_counts.now = old_counts.now;
    for (i, old_entry_counts) in old_counts.entries.iter().enumerate() {
        let Ok(old_id) = u32::try_from(i).map(EntryId) else { continue };
        if let Some(new_id) = map_entry_id(old_t, new_t, old_id)
            && let Some(slot) = new_counts.entries.get_mut(new_id.index())
        {
            *slot = old_entry_counts.clone();
        }
    }
    new_counts
}

fn migrate_marks(old_t: &Tables, old_marks: &Marks, new_plan: &Plan, new_idx: &NewIndex<'_>) -> Marks {
    let mut new_marks = Marks::new(new_plan);
    for (i, &mark) in old_marks.held.iter().enumerate() {
        let Some(name) = old_t.tasks.get(i).and_then(|r| old_t.string(r.name)) else { continue };
        if let Some(new_task) = new_idx.tasks.get(name)
            && let Some(slot) = new_marks.held.get_mut(new_task.index())
        {
            *slot = mark;
        }
    }
    new_marks
}

fn migrate_held_answers(old_t: &Tables, old_held: &MachineHeld, new_idx: &NewIndex<'_>) -> MachineHeld {
    let mut answers = Vec::new();
    for ans in &old_held.answers {
        let Some(name) = old_t.reads.get(ans.read.index()).and_then(|r| old_t.string(r.name)) else {
            continue;
        };
        if let Some(new_read) = new_idx.reads.get(name)
            && new_idx.t.read_answer(new_read).is_some_and(|ty| new_idx.t.fits(&ans.value, ty))
        {
            answers.push(HeldAnswer {
                read: new_read,
                value: ans.value.clone(),
            });
        }
    }
    MachineHeld { answers }
}

/// Migrate a persisted checkpoint (`disk.given`) onto `new_plan` so a post-adopt
/// relaunch (`restore` + `start`) loads cleanly and joins via `EventKind::Arrive`
/// instead of failing `Record::load` and refusing a fresh start as `Open`.
///
/// Supports both `Record::forwarded` checkpoints (which carry `owed.entry`) and
/// standalone `Record::give` checkpoints (which have empty `owed` and preserve
/// the full persisted slot + presentation snapshot).
fn migrate_given_checkpoint(
    old_plan: &Plan,
    old_saved: &Saved,
    new_plan: &Plan,
    new_idx: &NewIndex<'_>,
    new_held: &MachineHeld,
    fallback_now: nux_machine::Moment,
) -> Result<Saved, AdoptRefused> {
    let old_t = old_plan.tables();
    if old_saved.owed.tasks.is_empty()
        && let Some(owed) = old_saved.owed.entry.as_ref()
    {
        let old_entry = old_saved
            .entry
            .ok_or_else(|| AdoptRefused::IncompatibleState("persisted checkpoint has no entry".to_owned()))?;
        let new_entry = map_entry_id(old_t, new_plan.tables(), old_entry)
            .ok_or_else(|| AdoptRefused::IncompatibleState("persisted checkpoint entry removed in new plan".to_owned()))?;
        let migrated_known = migrate_known(old_t, &old_saved.known, new_idx)?;
        let fresh_counts = Counts::new(new_plan);
        let moment = old_saved.now.unwrap_or(owed.from);
        let (forwarded, _, _) = Record::forwarded(
            new_plan,
            &fresh_counts,
            old_saved.id,
            &migrated_known,
            new_held,
            new_entry,
            owed.args.clone(),
            old_saved.unsaid,
            if moment.0 == 0 { fallback_now } else { moment },
        )
        .map_err(|_| AdoptRefused::IncompatibleState("persisted checkpoint is incompatible with new plan".to_owned()))?;
        let mut saved = forwarded.save();
        saved.generation = old_saved.generation;
        Record::load(new_plan, saved.clone())
            .map_err(|_| AdoptRefused::IncompatibleState("migrated checkpoint failed reload against new plan".to_owned()))?;
        return Ok(saved);
    }

    let old_record = Record::load(old_plan, old_saved.clone())
        .map_err(|_| AdoptRefused::IncompatibleState("persisted checkpoint failed reload against old plan".to_owned()))?;
    let mut migrated = migrate_record(old_plan, &old_record, new_plan, new_idx)?;
    let given = migrated
        .give(new_plan)
        .map_err(|_| AdoptRefused::IncompatibleState("migrated checkpoint failed give against new plan".to_owned()))?;
    let mut saved = given.save();
    saved.generation = old_saved.generation;
    Record::load(new_plan, saved.clone())
        .map_err(|_| AdoptRefused::IncompatibleState("migrated checkpoint failed reload against new plan".to_owned()))?;
    Ok(saved)
}

fn migrate_record(
    old_plan: &Plan,
    old_record: &Record,
    new_plan: &Plan,
    new_idx: &NewIndex<'_>,
) -> Result<Record, AdoptRefused> {
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    if old_plan.router_slot().is_some() != new_plan.router_slot().is_some() {
        return Err(AdoptRefused::IncompatibleState(
            "router presence changed between old and new plan".to_owned(),
        ));
    }

    let old_saved = old_record.save();
    if old_saved.web_wait.is_some() {
        return Err(AdoptRefused::IncompatibleState(
            "cannot adopt plan while a web handoff is pending".to_owned(),
        ));
    }
    let fresh_new = Record::new(new_plan, RecordId(0))
        .map_err(|_| AdoptRefused::MachineRejected("new plan failed to initialize fresh record".to_owned()))?;
    let fresh_saved = fresh_new.save();

    // Entry.
    let new_entry = match old_saved.entry {
        None => None,
        Some(old_entry) => Some(
            map_entry_id(old_t, new_t, old_entry)
                .ok_or_else(|| AdoptRefused::MissingComponent("active entry removed from new plan".to_owned()))?,
        ),
    };

    // Root slots: every old root slot must still exist with a compatible type;
    // newly added root slots start at their declared initial values.
    let mut old_slots_entries: Vec<(&str, u32)> = Vec::with_capacity(old_t.slots.len());
    for (i, row) in old_t.slots.iter().enumerate() {
        let name = old_t
            .string(row.name)
            .ok_or_else(|| AdoptRefused::IncompatibleState("unnamed old root slot".to_owned()))?;
        let slot_num = u32::try_from(i).map_err(|_| AdoptRefused::IncompatibleState("slot index overflow".to_owned()))?;
        old_slots_entries.push((name, slot_num));
        if !new_idx.slots.contains_key(name) {
            return Err(AdoptRefused::IncompatibleState(format!(
                "root state slot `{name}` was removed in the new plan"
            )));
        }
    }
    let old_slots_by_name: SortedVecMap<&str, u32> = SortedVecMap::from_unsorted_vec(old_slots_entries);

    let mut new_slots: Vec<Value> = Vec::with_capacity(new_t.slots.len());
    for (i, new_row) in new_t.slots.iter().enumerate() {
        let name = new_t
            .string(new_row.name)
            .ok_or_else(|| AdoptRefused::IncompatibleState("unnamed new root slot".to_owned()))?;
        let new_slot_id = SlotId(u32::try_from(i).map_err(|_| AdoptRefused::IncompatibleState("slot index overflow".to_owned()))?);
        if let Some(&old_num) = old_slots_by_name.get(name) {
            let old_pos = old_num as usize;
            let old_slot_id = SlotId(old_num);
            let old_row = old_t
                .slots
                .get(old_pos)
                .ok_or_else(|| AdoptRefused::IncompatibleState("missing old slot row".to_owned()))?;
            let old_val = old_saved
                .slots
                .get(old_pos)
                .ok_or_else(|| AdoptRefused::IncompatibleState("missing old slot value".to_owned()))?;
            if old_saved.entry.is_none() {
                if !types_compatible(old_t, old_row.ty, new_t, new_row.ty, 0) {
                    return Err(AdoptRefused::IncompatibleState(format!(
                        "root state slot `{name}` type changed incompatibly"
                    )));
                }
                let init_val = fresh_saved
                    .slots
                    .get(i)
                    .cloned()
                    .ok_or_else(|| AdoptRefused::MachineRejected("missing fresh slot value".to_owned()))?;
                new_slots.push(init_val);
            } else if old_plan.router_slot() == Some(old_slot_id) {
                if new_plan.router_slot() != Some(new_slot_id) {
                    return Err(AdoptRefused::IncompatibleState("router slot changed".to_owned()));
                }
                new_slots.push(remap_router_slot_value(old_t, new_idx, old_val)?);
            } else {
                if !types_compatible(old_t, old_row.ty, new_t, new_row.ty, 0) {
                    return Err(AdoptRefused::IncompatibleState(format!(
                        "root state slot `{name}` type changed incompatibly"
                    )));
                }
                let migrated_val = if old_plan.kept_slots().contains(&old_slot_id) {
                    remap_kept_value(old_t, old_row.ty, new_idx, new_row.ty, old_val, 0)?
                } else {
                    old_val.clone()
                };
                if !new_t.fits(&migrated_val, new_row.ty) {
                    return Err(AdoptRefused::IncompatibleState(format!(
                        "root state slot `{name}` value does not fit new type"
                    )));
                }
                new_slots.push(migrated_val);
            }
        } else {
            let init_val = fresh_saved
                .slots
                .get(i)
                .cloned()
                .ok_or_else(|| AdoptRefused::MachineRejected("missing fresh slot value".to_owned()))?;
            new_slots.push(init_val);
        }
    }

    // Presented stack (non-router plans).
    let mut new_presented = Vec::with_capacity(old_saved.presented.len());
    for pres in &old_saved.presented {
        let old_row = old_t
            .routes
            .get(pres.route.index())
            .ok_or_else(|| AdoptRefused::IncompatibleState("old route row missing".to_owned()))?;
        let route_name = old_t
            .string(old_row.name)
            .ok_or_else(|| AdoptRefused::IncompatibleState("old route unnamed".to_owned()))?;
        let new_route = new_idx
            .routes
            .get(route_name)
            .ok_or_else(|| AdoptRefused::MissingComponent(format!("route `{route_name}` removed from new plan")))?;
        if !new_plan.goes_to(new_route) {
            return Err(AdoptRefused::MissingComponent(format!(
                "route `{route_name}` is no longer reachable in new plan"
            )));
        }
        let old_comp_name = old_t.components.get(old_row.component.index()).and_then(|c| old_t.string(c.name));
        let new_comp_name = new_t
            .routes
            .get(new_route.index())
            .and_then(|r| new_t.components.get(r.component.index()))
            .and_then(|c| new_t.string(c.name));
        if old_comp_name.is_none() || old_comp_name != new_comp_name {
            return Err(AdoptRefused::MissingComponent(format!(
                "component for live route `{route_name}` changed or was removed"
            )));
        }
        new_presented.push(Presented {
            route: new_route,
            instance: pres.instance,
        });
    }

    // Mutations.
    let mut old_mut_entries: Vec<(&str, u32)> = Vec::with_capacity(old_t.mutations.len());
    for (i, row) in old_t.mutations.iter().enumerate() {
        if let (Some(name), Ok(idx)) = (old_t.string(row.name), u32::try_from(i)) {
            old_mut_entries.push((name, idx));
            let active = old_saved.mutations.get(i).is_some_and(|m| {
                m.value.is_some() || m.failure.is_some() || !m.out.is_empty() || !m.waiting.is_empty()
            });
            if active && !new_idx.mutations.contains_key(name) {
                return Err(AdoptRefused::IncompatibleState(format!(
                    "active mutation `{name}` removed from new plan"
                )));
            }
        }
    }
    let old_muts_by_name: SortedVecMap<&str, u32> = SortedVecMap::from_unsorted_vec(old_mut_entries);
    let mut new_mutations = Vec::with_capacity(new_t.mutations.len());
    for new_row in &new_t.mutations {
        let name = new_t.string(new_row.name).unwrap_or_default();
        if let Some(&old_pos_u32) = old_muts_by_name.get(name) {
            let old_pos = old_pos_u32 as usize;
            let old_row = old_t
                .mutations
                .get(old_pos)
                .ok_or_else(|| AdoptRefused::IncompatibleState("missing old mutation row".to_owned()))?;
            let old_rec = old_saved
                .mutations
                .get(old_pos)
                .ok_or_else(|| AdoptRefused::IncompatibleState("missing old mutation record".to_owned()))?;
            if !types_compatible(old_t, old_row.ty, new_t, new_row.ty, 0) {
                return Err(AdoptRefused::IncompatibleState(format!("mutation `{name}` type changed")));
            }
            let mut mapped_out = Vec::with_capacity(old_rec.out.len());
            for out in &old_rec.out {
                let ext_name = old_t
                    .externs
                    .get(out.ext.index())
                    .and_then(|e| old_t.string(e.name))
                    .ok_or_else(|| AdoptRefused::IncompatibleState("missing old extern".to_owned()))?;
                let new_ext = new_idx
                    .externs
                    .get(ext_name)
                    .ok_or_else(|| AdoptRefused::IncompatibleState(format!("extern `{ext_name}` removed")))?;
                mapped_out.push(nux_machine::Out { id: out.id, ext: new_ext });
            }
            let mut mapped_waiting = Vec::with_capacity(old_rec.waiting.len());
            for w in &old_rec.waiting {
                let ext_name = old_t
                    .externs
                    .get(w.ext.index())
                    .and_then(|e| old_t.string(e.name))
                    .ok_or_else(|| AdoptRefused::IncompatibleState("missing old extern".to_owned()))?;
                let new_ext = new_idx
                    .externs
                    .get(ext_name)
                    .ok_or_else(|| AdoptRefused::IncompatibleState(format!("extern `{ext_name}` removed")))?;
                mapped_waiting.push(nux_machine::Waiting {
                    ext: new_ext,
                    arguments: w.arguments.clone(),
                });
            }
            new_mutations.push(MutationRecord {
                value: old_rec.value.clone(),
                failure: old_rec.failure.clone(),
                out: mapped_out,
                waiting: mapped_waiting,
            });
        } else {
            new_mutations.push(MutationRecord::default());
        }
    }

    // Reads.
    let old_reads_by_name: SortedVecMap<&str, u32> = SortedVecMap::from_unsorted_vec(
        old_t
            .reads
            .iter()
            .enumerate()
            .filter_map(|(i, row)| Some((old_t.string(row.name)?, u32::try_from(i).ok()?)))
            .collect(),
    );
    let mut new_reads = Vec::with_capacity(new_t.reads.len());
    for (i, new_row) in new_t.reads.iter().enumerate() {
        let name = new_t.string(new_row.name).unwrap_or_default();
        let new_read_id = ReadId(u32::try_from(i).map_err(|_| AdoptRefused::IncompatibleState("read index overflow".to_owned()))?);
        if let Some(&old_pos_u32) = old_reads_by_name.get(name) {
            let old_pos = old_pos_u32 as usize;
            let old_read_id = ReadId(old_pos_u32);
            let old_rec = old_saved
                .reads
                .get(old_pos)
                .ok_or_else(|| AdoptRefused::IncompatibleState("missing old read record".to_owned()))?;
            let compat = match (old_t.read_answer(old_read_id), new_t.read_answer(new_read_id)) {
                (Some(ot), Some(nt)) => types_compatible(old_t, ot, new_t, nt, 0),
                _ => false,
            };
            if !compat {
                return Err(AdoptRefused::IncompatibleState(format!("read `{name}` answer type changed")));
            }
            new_reads.push(old_rec.clone());
        } else {
            new_reads.push(ReadRecord::default());
        }
    }

    // Derives / stamps.
    let old_derives_by_name: SortedVecMap<&str, u32> = SortedVecMap::from_unsorted_vec(
        old_t
            .derives
            .iter()
            .enumerate()
            .filter_map(|(i, row)| Some((old_t.string(row.name)?, u32::try_from(i).ok()?)))
            .collect(),
    );
    let mut new_stamps = Vec::with_capacity(new_t.derives.len());
    for new_row in &new_t.derives {
        let name = new_t.string(new_row.name).unwrap_or_default();
        if new_row.fact
            && let Some(&old_pos_u32) = old_derives_by_name.get(name)
            && old_t.derives.get(old_pos_u32 as usize).is_some_and(|r| r.fact)
        {
            new_stamps.push(old_saved.stamps.get(old_pos_u32 as usize).copied().flatten());
        } else {
            new_stamps.push(None);
        }
    }

    // Tasks.
    let old_tasks_by_name: SortedVecMap<&str, u32> = SortedVecMap::from_unsorted_vec(
        old_t
            .tasks
            .iter()
            .enumerate()
            .filter_map(|(i, row)| Some((old_t.string(row.name)?, u32::try_from(i).ok()?)))
            .collect(),
    );
    let mut new_tasks = Vec::with_capacity(new_t.tasks.len());
    for new_row in &new_t.tasks {
        let name = new_t.string(new_row.name).unwrap_or_default();
        if let Some(&old_pos_u32) = old_tasks_by_name.get(name)
            && let Some(old_task) = old_saved.tasks.get(old_pos_u32 as usize)
        {
            new_tasks.push(old_task.clone());
        } else {
            new_tasks.push(TaskRecord::default());
        }
    }

    // Sends & held exposures.
    let remap_cause = |cause: Option<nux_machine::Cause>| -> Result<Option<nux_machine::Cause>, AdoptRefused> {
        let Some(c) = cause else { return Ok(None) };
        let task_name = old_t
            .tasks
            .get(c.task.index())
            .and_then(|r| old_t.string(r.name))
            .ok_or_else(|| AdoptRefused::IncompatibleState("send cause task missing".to_owned()))?;
        let new_task = new_idx
            .tasks
            .get(task_name)
            .ok_or_else(|| AdoptRefused::IncompatibleState(format!("task `{task_name}` removed")))?;
        Ok(Some(nux_machine::Cause { task: new_task, ..c }))
    };
    let mut new_sends = Vec::with_capacity(old_saved.sends.len());
    for s in &old_saved.sends {
        let ext_name = old_t
            .externs
            .get(s.send.index())
            .and_then(|e| old_t.string(e.name))
            .ok_or_else(|| AdoptRefused::IncompatibleState("send extern missing".to_owned()))?;
        let new_ext = new_idx
            .externs
            .get(ext_name)
            .ok_or_else(|| AdoptRefused::IncompatibleState(format!("extern `{ext_name}` removed")))?;
        new_sends.push(Sent {
            id: s.id,
            send: new_ext,
            fields: s.fields.clone(),
            cause: remap_cause(s.cause)?,
        });
    }
    let mut new_held_exposures = Vec::with_capacity(old_saved.held_exposures.len());
    for h in &old_saved.held_exposures {
        let read_name = old_t
            .reads
            .get(h.read.index())
            .and_then(|r| old_t.string(r.name))
            .ok_or_else(|| AdoptRefused::IncompatibleState("held exposure read missing".to_owned()))?;
        let ext_name = old_t
            .externs
            .get(h.send.index())
            .and_then(|e| old_t.string(e.name))
            .ok_or_else(|| AdoptRefused::IncompatibleState("held exposure extern missing".to_owned()))?;
        let new_read = new_idx
            .reads
            .get(read_name)
            .ok_or_else(|| AdoptRefused::IncompatibleState(format!("read `{read_name}` removed")))?;
        let new_ext = new_idx
            .externs
            .get(ext_name)
            .ok_or_else(|| AdoptRefused::IncompatibleState(format!("extern `{ext_name}` removed")))?;
        new_held_exposures.push(HeldExposure {
            read: new_read,
            send: new_ext,
            fields: h.fields.clone(),
            cause: remap_cause(h.cause)?,
        });
    }

    // Owed tasks: remap plan-local `TaskId`s by task name and verify each
    // destination task remains a compatible owable timed task.
    let mut new_owed_tasks = Vec::with_capacity(old_saved.owed.tasks.len());
    for item in &old_saved.owed.tasks {
        let old_row = old_t
            .tasks
            .get(item.task.index())
            .ok_or_else(|| AdoptRefused::IncompatibleState("owed task missing in old plan".to_owned()))?;
        let task_name = old_t
            .string(old_row.name)
            .ok_or_else(|| AdoptRefused::IncompatibleState("unnamed owed task".to_owned()))?;
        let new_task = new_idx
            .tasks
            .get(task_name)
            .ok_or_else(|| AdoptRefused::IncompatibleState(format!("owed task `{task_name}` removed")))?;
        let new_row = new_t
            .tasks
            .get(new_task.index())
            .ok_or_else(|| AdoptRefused::IncompatibleState(format!("owed task `{task_name}` missing in new plan")))?;
        let new_needs_client = new_t
            .actions
            .get(new_row.action.index())
            .is_some_and(primer_plan::ActionRow::needs_client);
        if new_row.within.is_none() || new_row.phone || !new_needs_client {
            return Err(AdoptRefused::IncompatibleState(format!(
                "owed task `{task_name}` is no longer an owable timed task in new plan"
            )));
        }
        new_owed_tasks.push(nux_machine::OwedTask {
            task: new_task,
            from: item.from,
            armed: item.armed,
            due: item.due,
        });
    }

    let new_known = migrate_known(old_t, &old_saved.known, new_idx)?;

    let new_saved = Saved {
        plan: new_plan.name(),
        version: new_t.header.version,
        id: old_saved.id,
        generation: old_saved.generation,
        counter: old_saved.counter,
        entry: new_entry,
        slots: new_slots,
        presented: new_presented,
        first_shown: old_saved.first_shown,
        ended: old_saved.ended,
        sends: new_sends,
        mutations: new_mutations,
        reads: new_reads,
        now: old_saved.now,
        known: new_known,
        stamps: new_stamps,
        tasks: new_tasks,
        owed: nux_machine::Owed {
            entry: old_saved.owed.entry,
            tasks: new_owed_tasks,
        },
        open: old_saved.open,
        given: old_saved.given,
        unsaid: old_saved.unsaid,
        held_exposures: new_held_exposures,
        web_wait: None,
    };

    Record::load(new_plan, new_saved)
        .map_err(|_| AdoptRefused::IncompatibleState("migrated record no longer fits the new plan".to_owned()))
}

/// Resolve the [`ComponentId`] of a nested node at `index` inside `nested`.
fn validate_nested_parent_order(nested: &[Nested]) -> Result<(), AdoptRefused> {
    for (idx, node) in nested.iter().enumerate() {
        if let Some(p) = node.parent
            && usize::try_from(p).ok().is_none_or(|pi| pi >= idx)
        {
            return Err(AdoptRefused::MachineRejected(format!(
                "nested node {idx} has invalid parent index {p} (must be < {idx})"
            )));
        }
    }
    Ok(())
}

/// Whether `region_id` on `comp` sits beneath an enclosing inline arm that is
/// NOT currently showing in `showing`.
fn region_inside_unmounted_arm_showing(
    plan: &Plan,
    comp: ComponentId,
    showing: &[Option<u32>],
    region_id: RegionId,
) -> bool {
    let t = plan.tables();
    let Some(start) = t.components.get(comp.index()).map(|row| row.regions.start) else {
        return false;
    };
    let mut held = plan.region_under(region_id);
    let mut steps = t.regions_of(comp).map_or(0, |s| s.len());
    while let Some(at) = held {
        let Some(steps_left) = steps.checked_sub(1) else {
            return false;
        };
        steps = steps_left;
        let shows = showing.get(at.region as usize).copied().flatten() == Some(at.arm);
        if !shows {
            return true;
        }
        let outer = RegionId(start.saturating_add(at.region));
        held = plan.region_under(outer);
    }
    false
}

/// Whether `region_id` on `comp` sits beneath an enclosing inline arm that is
/// NOT currently showing in `state.showing`.
fn region_inside_unmounted_arm(plan: &Plan, comp: ComponentId, state: &ComponentView, region_id: RegionId) -> bool {
    region_inside_unmounted_arm_showing(plan, comp, &state.showing, region_id)
}

/// Whether `region_id` on `comp` sits beneath any enclosing inline region
/// whose local region index is present in `hiding_regions`.
fn region_inside_hiding_arm(
    plan: &Plan,
    comp: ComponentId,
    hiding_regions: &EncodedSet<usize>,
    region_id: RegionId,
) -> bool {
    if hiding_regions.is_empty() {
        return false;
    }
    let t = plan.tables();
    let Some(start) = t.components.get(comp.index()).map(|row| row.regions.start) else {
        return false;
    };
    let mut held = plan.region_under(region_id);
    let mut steps = t.regions_of(comp).map_or(0, |s| s.len());
    while let Some(at) = held {
        let Some(steps_left) = steps.checked_sub(1) else {
            return false;
        };
        steps = steps_left;
        if hiding_regions.contains(&(at.region as usize)) {
            return true;
        }
        let outer = RegionId(start.saturating_add(at.region));
        held = plan.region_under(outer);
    }
    false
}

/// Enclosing inline-arm nesting depth of region `region_k` on `comp`, used to
/// process outer inline arms strictly before enclosed inner inline arms.
fn region_nesting_depth(plan: &Plan, comp: ComponentId, region_k: usize) -> usize {
    let t = plan.tables();
    let Some(start) = t.components.get(comp.index()).map(|row| row.regions.start) else {
        return 0;
    };
    let Ok(offset) = u32::try_from(region_k) else {
        return 0;
    };
    let mut held = plan.region_under(RegionId(start.saturating_add(offset)));
    let max_steps = t.regions_of(comp).map_or(0, |s| s.len());
    let mut depth = 0usize;
    while let Some(at) = held {
        if depth >= max_steps {
            break;
        }
        depth = depth.saturating_add(1);
        held = plan.region_under(RegionId(start.saturating_add(at.region)));
    }
    depth
}

fn nested_component_for_step(plan: &Plan, nested: &[Nested], parent: Option<u32>, step: &Step) -> Option<ComponentId> {
    let t = plan.tables();
    let region = t.regions.get(step.region.index())?;
    if region.kind == RegionKind::Children {
        let mut depth: usize = 0;
        let mut cur = parent;
        for _ in 0..=32 {
            let parent_idx = usize::try_from(cur?).ok()?;
            let parent_node = nested.get(parent_idx)?;
            let parent_region = t.regions.get(parent_node.step.region.index())?;
            if parent_region.kind == RegionKind::Children {
                depth = depth.saturating_add(1);
                cur = parent_node.parent;
                continue;
            }
            let arm_pos = match parent_node.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm_id = t.arm_at(parent_node.step.region, arm_pos)?;
            if let Some(fill) = t.arms.get(arm_id.index()).and_then(|row| row.slot) {
                if depth == 0 {
                    return Some(fill.component);
                }
                depth = depth.saturating_sub(1);
            }
            cur = parent_node.parent;
        }
        return None;
    }
    let arm_pos = match step.key {
        Key::Arm(arm) => arm,
        Key::Row(_) => 0,
    };
    let arm_id = t.arm_at(step.region, arm_pos)?;
    match t.arms.get(arm_id.index())?.shows {
        primer_plan::Shows::Component { component, .. } => Some(component),
        primer_plan::Shows::Object(_) => None,
    }
}

pub(crate) fn nested_component_in(plan: &Plan, nested: &[Nested], index: usize) -> Option<ComponentId> {
    let node = nested.get(index)?;
    nested_component_for_step(plan, nested, node.parent, &node.step)
}

/// Resolve the placing arm chain for `node` inside `nested` (innermost first),
/// matching `nux_machine::view::Tree::placed_arm_chain`.
fn placed_arm_chain_in(plan: &Plan, nested: &[Nested], node: Option<u32>) -> Vec<ArmId> {
    let t = plan.tables();
    let mut arms = Vec::new();
    let mut cur = node;
    for _ in 0..=32 {
        let Some(idx) = cur.and_then(|i| usize::try_from(i).ok()) else { break };
        let Some(n) = nested.get(idx) else { break };
        let Some(region) = t.regions.get(n.step.region.index()) else { break };
        if region.kind == RegionKind::Children {
            break;
        }
        let arm_pos = match n.step.key {
            Key::Arm(a) => a,
            Key::Row(_) => 0,
        };
        let Some(arm_id) = t.arm_at(n.step.region, arm_pos) else { break };
        let Some(arm_row) = t.arms.get(arm_id.index()) else { break };
        if !arm_row.is_placed() {
            break;
        }
        arms.push(arm_id);
        cur = n.parent;
        let Some(p_idx) = cur.and_then(|i| usize::try_from(i).ok()) else { break };
        let Some(p_comp) = nested_component_in(plan, nested, p_idx) else { break };
        if plan.single_use_wrapper(p_comp).is_none() {
            break;
        }
    }
    arms
}

/// Whether `node` in `nested` is a placed child (shares its parent's artboard).
fn is_placed_node(plan: &Plan, nested: &[Nested], node: Option<u32>) -> bool {
    let Some(idx) = node.and_then(|i| usize::try_from(i).ok()) else {
        return false;
    };
    let Some(n) = nested.get(idx) else {
        return false;
    };
    let t = plan.tables();
    let Some(region) = t.regions.get(n.step.region.index()) else {
        return false;
    };
    if region.kind == RegionKind::Children {
        return true;
    }
    let arm_pos = match n.step.key {
        Key::Arm(a) => a,
        Key::Row(_) => 0,
    };
    t.arm_at(n.step.region, arm_pos)
        .and_then(|arm| t.arms.get(arm.index()))
        .is_some_and(|row| row.is_placed())
}

/// Engine path for `node`: walks up past placed children to the artboard-owning
/// ancestor.
fn ab_owner_node_in(plan: &Plan, nested: &[Nested], mut node: Option<u32>) -> Option<u32> {
    while is_placed_node(plan, nested, node) {
        let Some(idx) = node.and_then(|i| usize::try_from(i).ok()) else {
            break;
        };
        node = nested.get(idx).and_then(|n| n.parent);
    }
    node
}

/// Engine path for `node`: walks up past placed children to the artboard-owning
/// ancestor.
pub(crate) fn engine_path_in(plan: &Plan, nested: &[Nested], node: Option<u32>) -> Vec<Step> {
    let mut rev = Vec::new();
    let mut cur = ab_owner_node_in(plan, nested, node);
    for _ in 0..=32 {
        let Some(idx) = cur.and_then(|i| usize::try_from(i).ok()) else {
            break;
        };
        let Some(n) = nested.get(idx) else {
            break;
        };
        rev.push(n.step.clone());
        cur = n.parent;
    }
    rev.reverse();
    rev
}

/// Convert a plan [`EngineValue`] to a [`CommandValue`] given the element's
/// object IDs (in engine space).
fn engine_command_value(t: &Tables, value: &EngineValue, obj_ids: &[u64]) -> Result<CommandValue, AdoptRefused> {
    match value {
        EngineValue::Number(n) => Ok(CommandValue::Number(*n)),
        EngineValue::Unsigned(u) => Ok(CommandValue::Unsigned(*u)),
        EngineValue::Bool(b) => Ok(CommandValue::Bool(*b)),
        EngineValue::Color(c) => Ok(CommandValue::Color(*c)),
        EngineValue::Text(s) => t
            .string(*s)
            .map(|text| CommandValue::Text(text.to_owned()))
            .ok_or_else(|| AdoptRefused::MachineRejected("missing string pool entry".to_owned())),
        EngineValue::Bytes(b) => Ok(CommandValue::Bytes(b.clone())),
        EngineValue::Object(pos) => obj_ids
            .get(*pos as usize)
            .copied()
            .map(CommandValue::Id)
            .ok_or_else(|| AdoptRefused::MachineRejected("element object reference out of range".to_owned())),
        EngineValue::Asset(s) => t
            .string(*s)
            .map(|text| CommandValue::Asset(text.to_owned()))
            .ok_or_else(|| AdoptRefused::MachineRejected("missing asset string pool entry".to_owned())),
    }
}

/// Effective constants for object `(el, pos)` in `plan`, including any
/// `site_constants` overrides from `placing_arms` (outermost wins, matching
/// `nux_machine::made::start` / `show`).
fn effective_constants(
    plan: &Plan,
    el: ElementId,
    pos: u32,
    placing_arms: &[ArmId],
    obj_ids: &[u64],
) -> Result<EncodedMap<u16, CommandValue>, AdoptRefused> {
    let t = plan.tables();
    let row = t
        .elements
        .get(el.index())
        .ok_or_else(|| AdoptRefused::MachineRejected("missing element row".to_owned()))?;
    let row_number = row.objects.start.saturating_add(pos);
    let constants = t
        .constants_of(row_number)
        .ok_or_else(|| AdoptRefused::MachineRejected("missing element constants".to_owned()))?;
    let mut map: EncodedMap<u16, CommandValue> = EncodedMap::new();
    for ConstantRow { property, value } in constants {
        map.insert(*property, engine_command_value(t, value, obj_ids)?);
    }
    if !placing_arms.is_empty()
        && let Some(root_idx) = plan.instance_root_index(el)
    {
        for &arm in placing_arms {
            if let Some(site) = t.site_constants_of(arm) {
                for SiteConstantRow { root, position, property, value } in site {
                    if *root == root_idx && *position == pos {
                        map.insert(*property, engine_command_value(t, value, &[])?);
                    }
                }
            }
        }
    }
    Ok(map)
}

/// Set of property keys set by constants (including `site_constants` overrides)
/// on object `(el, pos)` in `plan`.
fn constant_property_keys(
    plan: &Plan,
    el: ElementId,
    pos: u32,
    placing_arms: &[ArmId],
) -> Result<EncodedSet<u16>, AdoptRefused> {
    let t = plan.tables();
    let row = t
        .elements
        .get(el.index())
        .ok_or_else(|| AdoptRefused::MachineRejected("missing element row".to_owned()))?;
    let row_number = row.objects.start.saturating_add(pos);
    let constants = t
        .constants_of(row_number)
        .ok_or_else(|| AdoptRefused::MachineRejected("missing element constants".to_owned()))?;
    let mut keys: EncodedSet<u16> = constants.iter().map(|c| c.property).collect();
    if !placing_arms.is_empty()
        && let Some(root_idx) = plan.instance_root_index(el)
    {
        for &arm in placing_arms {
            if let Some(site) = t.site_constants_of(arm) {
                for SiteConstantRow { root, position, property, .. } in site {
                    if *root == root_idx && *position == pos {
                        keys.insert(*property);
                    }
                }
            }
        }
    }
    Ok(keys)
}

/// Set of `(element, pos, property)` targeted by bindings in `component`
/// (either direct `binding_targets` or parent `site_targets`). When
/// `include_every_frame` is true, both `When::Changes` and `When::EveryFrame`
/// bindings are included.
fn bound_properties_in_component_with(
    plan: &Plan,
    component: ComponentId,
    placing_arms: &[ArmId],
    include_every_frame: bool,
) -> EncodedSet<(ElementId, u32, u16)> {
    let t = plan.tables();
    let mut set = EncodedSet::new();
    if let Some(comp_row) = t.components.get(component.index())
        && let Some(bindings) = t.bindings_of(component)
    {
        for (offset, binding) in (0u32..).zip(bindings) {
            if !include_every_frame && binding.when != When::Changes {
                continue;
            }
            let bid = BindingId(comp_row.bindings.start.saturating_add(offset));
            for target in t.binding_targets_of(bid) {
                set.insert((target.element, target.position, target.property));
            }
        }
    }
    if !placing_arms.is_empty() {
        let roots = plan.instance_roots(component);
        for target in &t.site_targets {
            if placing_arms.contains(&target.arm)
                && let Some(&root_el) = roots.get(target.root as usize)
            {
                set.insert((root_el, target.position, target.property));
            }
        }
    }
    set
}

/// Set of `(element, pos, property)` targeted by any `When::Changes` binding in
/// `component` (either direct `binding_targets` or parent `site_targets`).
fn bound_properties_in_component(
    plan: &Plan,
    component: ComponentId,
    placing_arms: &[ArmId],
) -> EncodedSet<(ElementId, u32, u16)> {
    bound_properties_in_component_with(plan, component, placing_arms, false)
}

/// Collect live engine object IDs of every element in `old_state` (for
/// `instance_content` and all showing inline created arms).
fn collect_old_element_ids(
    old_plan: &Plan,
    old_comp: ComponentId,
    old_state: &ComponentView,
    old_ab_shared_defs: &[(ElementObjectId, u64)],
    old_remap: &IdRemap,
) -> EncodedMap<ElementId, Vec<u64>> {
    let old_t = old_plan.tables();
    let mut out = EncodedMap::new();
    let mut record_element = |el: ElementId, first_machine: u64| {
        let Some(row) = old_t.elements.get(el.index()) else { return };
        let Some(objs) = old_t.element_objects_of(el) else { return };
        let mut ids = Vec::with_capacity(objs.len());
        for (pos, obj) in (0u32..).zip(objs) {
            let m_id = if pos > 0 && obj.parent.is_none() {
                let def_key = ElementObjectId(row.objects.start.saturating_add(pos));
                old_ab_shared_defs
                    .binary_search_by_key(&def_key, |(k, _)| *k)
                    .ok()
                    .and_then(|idx| old_ab_shared_defs.get(idx))
                    .map(|(_, id)| *id)
                    .unwrap_or_else(|| first_machine.saturating_add(u64::from(pos)))
            } else {
                first_machine.saturating_add(u64::from(pos))
            };
            ids.push(old_remap.to_engine(m_id));
        }
        out.insert(el, ids);
    };

    if let Some(base) = old_state.made_with {
        for &el in old_plan.instance_content(old_comp) {
            if let Some(before) = old_plan.instance_place(el)
                && let Some(first) = base.checked_add(before)
            {
                record_element(el, first);
            }
        }
    }
    if let Some(regions) = old_t.regions_of(old_comp) {
        for (k, region) in regions.iter().enumerate() {
            let Some(arm_pos) = old_state.showing.get(k).copied().flatten() else {
                continue;
            };
            if matches!(region.kind, RegionKind::For | RegionKind::Children) {
                continue;
            }
            let Some(arm_id) = region.arms.nth(arm_pos) else { continue };
            let Some(arm_row) = old_t.arms.get(arm_id.index()) else { continue };
            if !arm_row.is_created_object() {
                continue;
            }
            let Some(base) = old_state.made.get(k).copied().flatten() else {
                continue;
            };
            for &el in old_plan.arm_content(arm_id) {
                if let Some((of_arm, before)) = old_plan.element_place(el)
                    && of_arm == arm_id
                    && let Some(first) = base.checked_add(before)
                {
                    record_element(el, first);
                }
            }
        }
    }
    out
}

/// Match regions of `old_comp` to regions of `new_comp`.
/// Returns `old_region_idx -> new_region_idx`.
fn match_regions(
    old_plan: &Plan,
    old_comp: ComponentId,
    new_plan: &Plan,
    new_comp: ComponentId,
    pairs: &PairIndex,
) -> EncodedMap<usize, usize> {
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    let (Some(old_regions), Some(new_regions)) = (old_t.regions_of(old_comp), new_t.regions_of(new_comp)) else {
        return EncodedMap::new();
    };
    let mut map: EncodedMap<usize, usize> = EncodedMap::new();
    let mut used_new: EncodedSet<usize> = EncodedSet::new();

    // Pass 1: exact pairing via paired inline elements (`ElementAt::Arm`).
    for (old_k, old_region) in old_regions.iter().enumerate() {
        for old_arm in old_region.arms.iter() {
            let matched_new_k = old_plan.arm_content(old_arm).iter().find_map(|old_el| {
                let new_el = pairs.old_to_new.get(old_el)?;
                let (new_arm, _) = new_plan.element_place(*new_el)?;
                let new_reg = new_t.arms.get(new_arm.index())?.region;
                let new_comp_row = new_t.components.get(new_comp.index())?;
                let offset = new_reg.0.checked_sub(new_comp_row.regions.start)?;
                let nk = usize::try_from(offset).ok()?;
                (nk < new_regions.len() && new_regions.get(nk)?.kind == old_region.kind).then_some(nk)
            });
            if let Some(nk) = matched_new_k
                && used_new.insert(nk)
            {
                map.insert(old_k, nk);
                break;
            }
        }
    }

    // Pass 2: match remaining regions by (kind, holder pairing, child component names).
    let holder_matches = |old_obj: ObjectId, new_obj: ObjectId| -> bool {
        if old_obj == ObjectId(0) && new_obj == ObjectId(0) {
            return true;
        }
        match (old_plan.made_object(old_comp, old_obj), new_plan.made_object(new_comp, new_obj)) {
            (Some((old_el, old_pos)), Some((new_el, new_pos))) => {
                pairs.old_to_new.get(&old_el) == Some(&new_el) && old_pos == new_pos
            }
            _ => false,
        }
    };
    fn arm_comp_names<'a>(t: &'a Tables, region: &primer_plan::RegionRow) -> Vec<Option<&'a str>> {
        region
            .arms
            .iter()
            .map(|arm| match t.arms.get(arm.index()).map(|r| r.shows) {
                Some(primer_plan::Shows::Component { component, .. }) => {
                    t.components.get(component.index()).and_then(|c| t.string(c.name))
                }
                _ => None,
            })
            .collect()
    }

    for (old_k, old_region) in old_regions.iter().enumerate() {
        if map.contains_key(&old_k) {
            continue;
        }
        let old_names = arm_comp_names(old_t, old_region);
        let found = new_regions.iter().enumerate().find(|(nk, new_region)| {
            !used_new.contains(nk)
                && new_region.kind == old_region.kind
                && holder_matches(old_region.object, new_region.object)
                && arm_comp_names(new_t, new_region) == old_names
        });
        if let Some((nk, _)) = found {
            used_new.insert(nk);
            map.insert(old_k, nk);
        }
    }

    map
}

/// Match internal sub-objects of a paired element (`old_el <-> new_el`) whose
/// root object (`pos == 0`) has matching `kind`.
///
/// Returns:
/// - `new_to_old`: `new_pos -> old_pos` for matched objects (always includes `0 -> 0`)
/// - `old_matched`: set of matched `old_pos`
fn match_element_sub_objects(
    old_objs: &[primer_plan::ElementObjectRow],
    new_objs: &[primer_plan::ElementObjectRow],
) -> (EncodedMap<u32, u32>, EncodedSet<u32>) {
    let mut new_to_old: EncodedMap<u32, u32> = EncodedMap::new();
    let mut old_matched: EncodedSet<u32> = EncodedSet::new();
    if old_objs.is_empty() || new_objs.is_empty() {
        return (new_to_old, old_matched);
    }
    new_to_old.insert(0, 0);
    old_matched.insert(0);

    // Group old sub-objects by (parent, kind) in order.
    let mut old_buckets: EncodedMap<(Option<u32>, u16), Vec<u32>> = EncodedMap::new();
    for (pos, obj) in (0u32..).zip(old_objs).skip(1) {
        if let Some(bucket) = old_buckets.get_or_default((obj.parent, obj.kind)) {
            bucket.push(pos);
        }
    }
    let mut bucket_cursor: EncodedMap<(Option<u32>, u16), usize> = EncodedMap::new();

    for (new_pos, new_obj) in (0u32..).zip(new_objs).skip(1) {
        let mapped_parent = match new_obj.parent {
            None => Some(None),
            Some(np) => new_to_old.get(&np).copied().map(Some),
        };
        let Some(old_parent) = mapped_parent else {
            continue;
        };
        let key = (old_parent, new_obj.kind);
        if let Some(cursor) = bucket_cursor.get_or_insert(key, 0)
            && let Some(old_pos) = old_buckets.get(&key).and_then(|v| v.get(*cursor)).copied()
        {
            *cursor = cursor.saturating_add(1);
            new_to_old.insert(new_pos, old_pos);
            old_matched.insert(old_pos);
        }
    }
    (new_to_old, old_matched)
}

/// Compute the Longest Increasing Subsequence indices of `seq` (returns the set
/// of elements in `seq` that belong to one LIS).
fn lis_elements(seq: &[usize]) -> EncodedSet<usize> {
    if seq.is_empty() {
        return EncodedSet::new();
    }
    let n = seq.len();
    let mut tails: Vec<usize> = Vec::with_capacity(n);
    let mut tail_idx: Vec<usize> = Vec::with_capacity(n);
    let mut prev: Vec<Option<usize>> = vec![None; n];

    for (i, &val) in seq.iter().enumerate() {
        let pos = tails.partition_point(|&x| x < val);
        if pos > 0 {
            if let Some(p_slot) = prev.get_mut(i) {
                *p_slot = tail_idx.get(pos.saturating_sub(1)).copied();
            }
        }
        if pos == tails.len() {
            tails.push(val);
            tail_idx.push(i);
        } else {
            if let Some(t) = tails.get_mut(pos) {
                *t = val;
            }
            if let Some(ti) = tail_idx.get_mut(pos) {
                *ti = i;
            }
        }
    }
    let mut kept = EncodedSet::new();
    let mut cur = tail_idx.last().copied();
    while let Some(i) = cur {
        if let Some(&val) = seq.get(i) {
            kept.insert(val);
        }
        cur = prev.get(i).copied().flatten();
    }
    kept
}

/// Live content group (either an instance's `instance_content` or a showing
/// inline arm's `arm_content`) to be assigned machine IDs after structural diff.
/// Artboard owner key for pooling parentless trailing `shared_defs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum AbOwnerKey {
    /// Empty command-built surface: all rows on one native page share a single
    /// artboard, pooled on the page's bottom row.
    Page(u64),
    /// Non-empty `.riv` surface: each non-placed component node owns its own
    /// artboard.
    Node(u64, Option<u32>),
}

impl EncodedKey for AbOwnerKey {
    type Raw = (u64, u64);

    #[inline]
    fn to_raw(self) -> (u64, u64) {
        match self {
            Self::Page(p) => (p.wrapping_shr(1), (p & 1).wrapping_shl(63)),
            Self::Node(n, opt) => {
                let opt_raw = match opt {
                    None => 0u64,
                    Some(v) => u64::from(v).saturating_add(1),
                };
                let hi = 1u64.wrapping_shl(63) | n.wrapping_shr(1);
                let lo = (n & 1).wrapping_shl(63) | opt_raw.wrapping_shl(30);
                (hi, lo)
            }
        }
    }

    #[inline]
    fn from_raw((hi, lo): (u64, u64)) -> Self {
        let val = (hi & 0x7FFF_FFFF_FFFF_FFFF).wrapping_shl(1) | lo.wrapping_shr(63);
        if hi.wrapping_shr(63) == 0 {
            Self::Page(val)
        } else {
            let opt_raw = lo.wrapping_shr(30) & 0x1_FFFF_FFFF;
            let opt = opt_raw.checked_sub(1).map(|v| v as u32);
            Self::Node(val, opt)
        }
    }
}

/// Staged writes for one `InstanceView` during adoption, assembled in safe
/// causal order (`End` -> `Create` -> `MoveId` -> `SetId` -> `Drop`) so new
/// parents are created, reparented paired descendants are moved out, and all
/// constant property updates land BEFORE doomed ancestors are dropped (so
/// `nux-engine`'s `Scene::validate_stream` never flags rescued children with
/// `BeingDropped`).
#[derive(Default)]
struct AdoptWrites {
    ends: Vec<Write>,
    creates: Vec<Write>,
    moves: Vec<Write>,
    drops: Vec<Write>,
    sets: Vec<Write>,
    /// Follow-up drop waves for surviving drops inside moved subtrees whose
    /// pre-batch ancestry passed through an outer drop in an earlier wave
    /// (avoiding `Scene::validate_stream`'s pre-batch `DropInsideDrop`).
    post_drop_batches: Vec<Vec<Write>>,
}

impl AdoptWrites {
    fn finish_batches(self) -> Vec<Vec<Write>> {
        let cap = self
            .ends
            .len()
            .saturating_add(self.creates.len())
            .saturating_add(self.moves.len())
            .saturating_add(self.sets.len())
            .saturating_add(self.drops.len());
        let mut primary = Vec::with_capacity(cap);
        primary.extend(self.ends);
        primary.extend(self.creates);
        primary.extend(self.moves);
        primary.extend(self.sets);
        primary.extend(self.drops);
        let mut batches = Vec::with_capacity(1usize.saturating_add(self.post_drop_batches.len()));
        if !primary.is_empty() {
            batches.push(primary);
        }
        for wave in self.post_drop_batches {
            if !wave.is_empty() {
                batches.push(wave);
            }
        }
        batches
    }
}

struct AssignedContentGroup {
    /// Target node in the migrated `InstanceView` (`None` = root, `Some(idx)` = `nested[idx]`).
    node: Option<u32>,
    /// `None` for `made_with`, `Some(region_k)` for `made[region_k]`.
    region_k: Option<usize>,
    /// Artboard owner node in `new_instances[iv_idx]` (`None` for root or
    /// `Some(idx)` for non-placed nested artboard; on empty surfaces pooled onto
    /// the native page's bottom row).
    ab_owner_node: Option<u32>,
    /// Live engine IDs of every object in this content group in new plan order.
    /// `None` marks a non-owning pooled `shared_def` slot (which does not map in
    /// `IdRemap` so bijectivity is preserved).
    live_ids: Vec<Option<u64>>,
    /// Parentless trailing definition objects `(ElementObjectId, engine_id)`
    /// owned (first-created or kept) by this content group.
    shared_defs: Vec<(ElementObjectId, u64)>,
}

/// Migrate component own slots and props for one live instance, checking full
/// structural compatibility, applying any caller-supplied `prop_overrides`
/// before evaluating newly added state slot initializers, and preserving live
/// slot values by name.
#[allow(clippy::too_many_arguments)]
fn migrate_component_slots_and_props(
    old_plan: &Plan,
    old_comp: ComponentId,
    old_state: &ComponentView,
    new_plan: &Plan,
    new_comp: ComponentId,
    prop_overrides: &[(u32, Value)],
    environment: nux_machine::Environment,
    place: nux_machine::Place,
) -> Result<(Vec<Value>, Vec<Value>), AdoptRefused> {
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    let comp_name = old_t
        .components
        .get(old_comp.index())
        .and_then(|c| old_t.string(c.name))
        .unwrap_or("<component>");

    let old_props = old_t
        .props_of(old_comp)
        .ok_or_else(|| AdoptRefused::IncompatibleState(format!("missing old props for `{comp_name}`")))?;
    let new_props = new_t
        .props_of(new_comp)
        .ok_or_else(|| AdoptRefused::IncompatibleState(format!("missing new props for `{comp_name}`")))?;
    let old_slots = old_t
        .component_slots_of(old_comp)
        .ok_or_else(|| AdoptRefused::IncompatibleState(format!("missing old slots for `{comp_name}`")))?;
    let new_slots = new_t
        .component_slots_of(new_comp)
        .ok_or_else(|| AdoptRefused::IncompatibleState(format!("missing new slots for `{comp_name}`")))?;

    // Validate caller-supplied prop overrides upfront so newly added slot
    // initializers observe the updated props.
    let mut override_by_idx: EncodedMap<usize, Value> = EncodedMap::new();
    for &(pos, ref val) in prop_overrides {
        let idx = usize::try_from(pos)
            .map_err(|_| AdoptRefused::IncompatibleState("root prop index out of range".to_owned()))?;
        let prop_row = new_props
            .get(idx)
            .ok_or_else(|| AdoptRefused::IncompatibleState(format!("root prop index {pos} out of range")))?;
        let fits = match prop_row.ty {
            PropType::Value(ty) => new_t.fits(val, ty),
            PropType::Action(_) => *val == Value::None,
        };
        if !fits {
            return Err(AdoptRefused::IncompatibleState(format!(
                "root prop index {pos} value does not fit new prop type"
            )));
        }
        override_by_idx.insert(idx, val.clone());
    }

    // Index new props & slots by name.
    let new_props_by_name: SortedVecMap<&str, u32> = SortedVecMap::from_unsorted_vec(
        new_props
            .iter()
            .enumerate()
            .filter_map(|(i, p)| Some((new_t.string(p.name)?, u32::try_from(i).ok()?)))
            .collect(),
    );
    let mut old_props_entries: Vec<(&str, u32)> = Vec::with_capacity(old_props.len());
    for (i, p) in old_props.iter().enumerate() {
        let name = old_t.string(p.name).unwrap_or_default();
        if let Ok(idx) = u32::try_from(i) {
            old_props_entries.push((name, idx));
        }
        let Some(&new_i_u32) = new_props_by_name.get(name) else {
            return Err(AdoptRefused::IncompatibleState(format!(
                "prop `{name}` on live component `{comp_name}` was removed"
            )));
        };
        let Some(new_p) = new_props.get(new_i_u32 as usize) else {
            return Err(AdoptRefused::IncompatibleState(format!("prop `{name}` missing")));
        };
        let Some(old_val) = old_state.props.get(i) else {
            return Err(AdoptRefused::IncompatibleState(format!("prop `{name}` value missing")));
        };
        match (p.ty, new_p.ty) {
            (PropType::Value(ot), PropType::Value(nt)) => {
                if !types_compatible(old_t, ot, new_t, nt, 0) || !new_t.fits(old_val, nt) {
                    return Err(AdoptRefused::IncompatibleState(format!(
                        "prop `{name}` on live component `{comp_name}` changed type incompatibly"
                    )));
                }
            }
            (PropType::Action(op), PropType::Action(np)) => {
                if !types_compatible(old_t, op, new_t, np, 0) {
                    return Err(AdoptRefused::IncompatibleState(format!(
                        "action prop `{name}` on live component `{comp_name}` changed signature incompatibly"
                    )));
                }
            }
            _ => {
                return Err(AdoptRefused::IncompatibleState(format!(
                    "prop `{name}` on live component `{comp_name}` changed kind incompatibly"
                )));
            }
        }
    }
    let old_props_by_name: SortedVecMap<&str, u32> = SortedVecMap::from_unsorted_vec(old_props_entries);

    let new_slots_by_name: SortedVecMap<&str, u32> = SortedVecMap::from_unsorted_vec(
        new_slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| Some((new_t.string(s.name)?, u32::try_from(i).ok()?)))
            .collect(),
    );
    let mut old_slots_entries: Vec<(&str, u32)> = Vec::with_capacity(old_slots.len());
    for (i, s) in old_slots.iter().enumerate() {
        let name = old_t.string(s.name).unwrap_or_default();
        if let Ok(idx) = u32::try_from(i) {
            old_slots_entries.push((name, idx));
        }
        let Some(&new_i_u32) = new_slots_by_name.get(name) else {
            return Err(AdoptRefused::IncompatibleState(format!(
                "state field `{name}` on live component `{comp_name}` was removed"
            )));
        };
        let Some(new_s) = new_slots.get(new_i_u32 as usize) else {
            return Err(AdoptRefused::IncompatibleState(format!("state field `{name}` missing")));
        };
        let Some(old_val) = old_state.slots.get(i) else {
            return Err(AdoptRefused::IncompatibleState(format!("state field `{name}` value missing")));
        };
        if !types_compatible(old_t, s.ty, new_t, new_s.ty, 0) || !new_t.fits(old_val, new_s.ty) {
            return Err(AdoptRefused::IncompatibleState(format!(
                "state field `{name}` on live component `{comp_name}` changed type incompatibly"
            )));
        }
    }
    let old_slots_by_name: SortedVecMap<&str, u32> = SortedVecMap::from_unsorted_vec(old_slots_entries);

    // Build effective prop values (applying `prop_overrides` on top of migrated
    // old props so any newly added state slot initializes from the updated props).
    let mut given_props: Vec<(u32, Value)> = Vec::new();
    let mut needs_defaults = false;
    for (new_i, new_p) in new_props.iter().enumerate() {
        let name = new_t.string(new_p.name).unwrap_or_default();
        if let Some(val) = override_by_idx.get(&new_i) {
            if let Ok(pos) = u32::try_from(new_i) {
                given_props.push((pos, val.clone()));
            }
        } else if let Some(&old_i_u32) = old_props_by_name.get(name)
            && let Some(val) = old_state.props.get(old_i_u32 as usize)
        {
            if let Ok(pos) = u32::try_from(new_i) {
                given_props.push((pos, val.clone()));
            }
        } else {
            needs_defaults = true;
        }
    }
    for new_s in new_slots {
        let name = new_t.string(new_s.name).unwrap_or_default();
        if !old_slots_by_name.contains_key(name) {
            needs_defaults = true;
        }
    }

    let defaults = if needs_defaults {
        let (slots, props) =
            component_initial_slots_and_props(new_plan, new_comp, &given_props, &[], environment, place)
                .map_err(|_| AdoptRefused::MachineRejected(format!("failed to initialize new fields on `{comp_name}`")))?;
        Some((slots, props))
    } else {
        None
    };

    let mut migrated_props = Vec::with_capacity(new_props.len());
    for (new_i, new_p) in new_props.iter().enumerate() {
        let name = new_t.string(new_p.name).unwrap_or_default();
        if let Some(val) = override_by_idx.get(&new_i) {
            migrated_props.push(val.clone());
        } else if let Some(&old_i_u32) = old_props_by_name.get(name)
            && let Some(val) = old_state.props.get(old_i_u32 as usize)
        {
            migrated_props.push(val.clone());
        } else if let Some(val) = defaults.as_ref().and_then(|(_, props)| props.get(new_i)) {
            migrated_props.push(val.clone());
        } else {
            migrated_props.push(Value::None);
        }
    }

    let mut migrated_slots = Vec::with_capacity(new_slots.len());
    for (new_i, new_s) in new_slots.iter().enumerate() {
        let name = new_t.string(new_s.name).unwrap_or_default();
        if let Some(&old_i_u32) = old_slots_by_name.get(name)
            && let Some(val) = old_state.slots.get(old_i_u32 as usize)
        {
            migrated_slots.push(val.clone());
        } else if let Some(val) = defaults.as_ref().and_then(|(slots, _)| slots.get(new_i)) {
            migrated_slots.push(val.clone());
        } else {
            return Err(AdoptRefused::MachineRejected(format!(
                "could not initialize new state slot `{name}` on `{comp_name}`"
            )));
        }
    }

    Ok((migrated_slots, migrated_props))
}

/// Ordered map key wrapping [`ObjectRef`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ParentKey {
    File(u32),
    Id(u64),
}

impl From<ObjectRef> for ParentKey {
    fn from(r: ObjectRef) -> Self {
        match r {
            ObjectRef::File(o) => ParentKey::File(o.0),
            ObjectRef::Id(id) => ParentKey::Id(id),
        }
    }
}

impl From<ParentKey> for ObjectRef {
    fn from(k: ParentKey) -> Self {
        match k {
            ParentKey::File(o) => ObjectRef::File(ObjectId(o)),
            ParentKey::Id(id) => ObjectRef::Id(id),
        }
    }
}

impl EncodedKey for ParentKey {
    type Raw = (u64, u64);

    #[inline]
    fn to_raw(self) -> (u64, u64) {
        match self {
            Self::File(o) => (0, u64::from(o)),
            Self::Id(id) => (1, id),
        }
    }

    #[inline]
    fn from_raw((tag, val): (u64, u64)) -> Self {
        if tag == 0 {
            Self::File(val as u32)
        } else {
            Self::Id(val)
        }
    }
}

/// Resolve an element's parent [`ParentKey`] in live engine IDs.
fn resolve_element_parent(
    plan: &Plan,
    el: ElementId,
    node_elem_ids: &EncodedMap<ElementId, Vec<u64>>,
    holder_resolver: &dyn Fn(ObjectId, &EncodedMap<ElementId, Vec<u64>>) -> Option<ObjectRef>,
) -> Option<ParentKey> {
    let t = plan.tables();
    let row = t.elements.get(el.index())?;
    match row.at {
        ElementAt::Instance { holder, .. } => holder_resolver(holder, node_elem_ids).map(ParentKey::from),
        ElementAt::Arm(arm_id) => {
            let region = t.arms.get(arm_id.index())?.region;
            let holder = t.regions.get(region.index())?.object;
            holder_resolver(holder, node_elem_ids).map(ParentKey::from)
        }
        ElementAt::Under { element, position } => node_elem_ids
            .get(&element)
            .and_then(|ids| ids.get(position as usize))
            .copied()
            .map(ParentKey::Id),
    }
}

/// Returns `true` if object `(old_el, old_pos)` had any constant or bound
/// property key that is neither constant-set nor bound on `(new_el, new_pos)`.
#[allow(clippy::too_many_arguments)]
fn object_has_removed_property(
    old_plan: &Plan,
    old_el: ElementId,
    old_pos: u32,
    old_placing_arms: &[ArmId],
    old_bound_all: &EncodedSet<(ElementId, u32, u16)>,
    new_plan: &Plan,
    new_el: ElementId,
    new_pos: u32,
    new_placing_arms: &[ArmId],
    new_bound_all: &EncodedSet<(ElementId, u32, u16)>,
) -> Result<bool, AdoptRefused> {
    let mut old_props = constant_property_keys(old_plan, old_el, old_pos, old_placing_arms)?;
    for (el, pos, prop) in old_bound_all.iter() {
        if el == old_el && pos == old_pos {
            old_props.insert(prop);
        }
    }
    if old_props.is_empty() {
        return Ok(false);
    }
    let mut new_props = constant_property_keys(new_plan, new_el, new_pos, new_placing_arms)?;
    for (el, pos, prop) in new_bound_all.iter() {
        if el == new_el && pos == new_pos {
            new_props.insert(prop);
        }
    }
    Ok(old_props.iter().any(|prop| !new_props.contains(&prop)))
}

/// Schema type key for `LayoutComponent` (`NodeKind::Box`).
const TYPE_LAYOUT_COMPONENT: u16 = 409;
/// Schema type key for `BoxFilter` (at most one active per owner box).
const TYPE_BOX_FILTER: u16 = 61006;

/// Whether `kind` can be independently dropped by `Scene::validate_stream`
/// (layout boxes and attachable record/shader/filter nodes).
fn is_droppable_sub_object_kind(kind: u16) -> bool {
    matches!(
        kind,
        TYPE_LAYOUT_COMPONENT
            | TYPE_BOX_FILTER
            | 62001 // LiveStep
            | 62002 // LiveStepUnit
            | 62003 // LiveFlight
            | 63001 // ShaderEffect
            | 63002 // ShaderPaint
    )
}

/// Whether `kind` can be created directly under an already-existing (retained)
/// parent in `Scene::validate_stream` without triggering `ParentNotNew`.
fn is_creatable_under_retained_kind(kind: u16) -> bool {
    matches!(
        kind,
        TYPE_LAYOUT_COMPONENT
            | 524   // ElasticScrollPhysics
            | 525   // ClampedScrollPhysics
            | 647   // ScriptedTransition
            | 972   // ScriptedInterpolator
            | 60005 // PropertyTransition
            | TYPE_BOX_FILTER
            | 62001 // LiveStep
            | 62002 // LiveStepUnit
            | 62003 // LiveFlight
            | 63001 // ShaderEffect
            | 63002 // ShaderPaint
    )
}

/// Check whether `(old_el, new_el)` can be paired in-place without emitting any
/// `Scene::validate_stream`-illegal sub-object `Create` (`ParentNotNew` / duplicate
/// `BoxFilter`) or `Drop` (`DropNotLayoutBox` / `DropInsideDrop`).
///
/// When in-place pairing is valid, returns `Ok(Some((new_to_old_pos, old_matched)))`.
/// Otherwise returns `Ok(None)` so the caller falls back cleanly to recreating the
/// owning layout box, rescuing paired child elements via `MoveId`, and dropping
/// the old layout box.
type InPlaceSubObjectMatch = (EncodedMap<u32, u32>, EncodedSet<u32>);

#[allow(clippy::too_many_arguments)]
fn match_element_in_place(
    old_plan: &Plan,
    old_el: ElementId,
    old_elem_ids: &EncodedMap<ElementId, Vec<u64>>,
    old_placing_arms: &[ArmId],
    old_bound_all: &EncodedSet<(ElementId, u32, u16)>,
    new_plan: &Plan,
    new_el: ElementId,
    new_placing_arms: &[ArmId],
    new_bound_all: &EncodedSet<(ElementId, u32, u16)>,
    old_parent_dropped: bool,
) -> Result<Option<InPlaceSubObjectMatch>, AdoptRefused> {
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    let Some(old_objs) = old_t.element_objects_of(old_el) else {
        return Ok(None);
    };
    let Some(new_objs) = new_t.element_objects_of(new_el) else {
        return Ok(None);
    };
    let (Some(old_root), Some(new_root)) = (old_objs.first(), new_objs.first()) else {
        return Ok(None);
    };
    if old_root.kind != new_root.kind || !old_elem_ids.contains_key(&old_el) {
        return Ok(None);
    }
    if object_has_removed_property(
        old_plan,
        old_el,
        0,
        old_placing_arms,
        old_bound_all,
        new_plan,
        new_el,
        0,
        new_placing_arms,
        new_bound_all,
    )? {
        return Ok(None);
    }

    let (mut new_to_old_pos, mut old_matched) = match_element_sub_objects(old_objs, new_objs);
    for (new_pos, new_obj) in (0u32..).zip(new_objs).skip(1) {
        let Some(&old_pos) = new_to_old_pos.get(&new_pos) else {
            continue;
        };
        let parent_unmatched = new_obj
            .parent
            .is_some_and(|p| p > 0 && !new_to_old_pos.contains_key(&p));
        let prop_removed = object_has_removed_property(
            old_plan,
            old_el,
            old_pos,
            old_placing_arms,
            old_bound_all,
            new_plan,
            new_el,
            new_pos,
            new_placing_arms,
            new_bound_all,
        )?;
        if parent_unmatched || prop_removed {
            new_to_old_pos.remove(&new_pos);
            old_matched.remove(&old_pos);
        }
    }

    // Verify every unmatched parented old sub-object is independently droppable
    // (and does not trigger `DropInsideDrop` when this element's old ancestor
    // is being dropped in the same batch).
    let mut dropped_sub: EncodedSet<u32> = EncodedSet::new();
    for (old_pos, old_obj) in (0u32..).zip(old_objs).skip(1) {
        if old_matched.contains(&old_pos) {
            continue;
        }
        dropped_sub.insert(old_pos);
        if old_obj.parent.is_some_and(|p| !dropped_sub.contains(&p))
            && (old_parent_dropped || !is_droppable_sub_object_kind(old_obj.kind))
        {
            return Ok(None);
        }
    }

    // Verify every newly created parented sub-object attached directly to a
    // retained parent sub-object is allowed under `!parent_is_new` in
    // `Scene::validate_stream` (and never creates a duplicate `BoxFilter`).
    for (new_pos, new_obj) in (0u32..).zip(new_objs).skip(1) {
        if new_to_old_pos.contains_key(&new_pos) {
            continue;
        }
        let Some(np) = new_obj.parent else {
            continue;
        };
        if let Some(&mapped_old_parent) = new_to_old_pos.get(&np) {
            if !is_creatable_under_retained_kind(new_obj.kind) {
                return Ok(None);
            }
            if new_obj.kind == TYPE_BOX_FILTER
                && old_objs
                    .iter()
                    .skip(1)
                    .any(|o| o.parent == Some(mapped_old_parent) && o.kind == TYPE_BOX_FILTER)
            {
                return Ok(None);
            }
        }
    }

    Ok(Some((new_to_old_pos, old_matched)))
}

/// Reconcile one content slice (`old_elements` vs `new_elements`) within a
/// live component instance, keeping engine IDs for paired elements, staging
/// `Create` / `Drop` / `SetId` writes, and recording the assigned live engine
/// IDs for every element in `new_elements`.
///
/// Element-root `after` anchors and `MoveId` writes are resolved across all
/// mounted content groups by [`reconcile_tree_sibling_order`] once the entire
/// tree's element IDs are known.
#[allow(clippy::too_many_arguments)]
fn reconcile_content_elements(
    old_plan: &Plan,
    old_comp: ComponentId,
    old_elements: &[ElementId],
    old_elem_ids: &EncodedMap<ElementId, Vec<u64>>,
    old_placing_arms: &[ArmId],
    new_plan: &Plan,
    new_comp: ComponentId,
    new_elements: &[ElementId],
    new_placing_arms: &[ArmId],
    new_holder_ref: HolderResolver<'_>,
    pairs: &PairIndex,
    ended_motion_elements: &EncodedSet<ElementId>,
    engine_path: &[Step],
    engine_next_id: &mut u64,
    preseeded_shared_defs: &EncodedMap<ElementObjectId, u64>,
    pooled_shared_defs: &mut EncodedMap<ElementObjectId, u64>,
    kept_old_out: &mut EncodedSet<ElementId>,
    new_elem_ids_out: &mut EncodedMap<ElementId, Vec<u64>>,
    pooled_skip_out: &mut EncodedSet<(ElementId, u32)>,
    new_obj_was_created: &mut CompactSet<u64>,
    created_root_ids_out: &mut CompactSet<u64>,
    shared_defs_out: &mut Vec<(ElementObjectId, u64)>,
    writes_out: &mut AdoptWrites,
) -> Result<(), AdoptRefused> {
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();

    let new_set: EncodedSet<ElementId> = new_elements.iter().copied().collect();
    let old_bound = bound_properties_in_component(old_plan, old_comp, old_placing_arms);
    let new_bound = bound_properties_in_component(new_plan, new_comp, new_placing_arms);
    let old_bound_all = bound_properties_in_component_with(old_plan, old_comp, old_placing_arms, true);
    let new_bound_all = bound_properties_in_component_with(new_plan, new_comp, new_placing_arms, true);

    // Determine effective element pairings within this live content group.
    // Elements whose root or non-droppable/non-attachable sub-object cannot be
    // updated in place — or whose live properties were mutated by an ended
    // motion that was removed or changed in `new_plan` — fall back cleanly to
    // Create + MoveId-rescue children + Drop so schema defaults are restored.
    //
    // Cross-group holder drops are NOT suppressed here: `finalize_drops_with_moves`
    // prunes redundant drops and stratifies post-move drops once every content
    // group and move is known.
    let mut paired_old_to_new: EncodedMap<ElementId, ElementId> = EncodedMap::new();
    let mut paired_new_to_old: EncodedMap<ElementId, ElementId> = EncodedMap::new();
    let mut prematched_subs: EncodedMap<ElementId, InPlaceSubObjectMatch> = EncodedMap::new();
    for &old_el in old_elements {
        if ended_motion_elements.contains(&old_el) {
            continue;
        }
        let old_parent_dropped = match old_t.elements.get(old_el.index()).map(|r| r.at) {
            Some(ElementAt::Under { element, .. }) => !paired_old_to_new.contains_key(&element),
            Some(ElementAt::Instance { .. } | ElementAt::Arm(_)) | None => false,
        };
        if let Some(&new_el) = pairs.old_to_new.get(&old_el)
            && new_set.contains(&new_el)
            && let Some(sub_match) = match_element_in_place(
                old_plan,
                old_el,
                old_elem_ids,
                old_placing_arms,
                &old_bound_all,
                new_plan,
                new_el,
                new_placing_arms,
                &new_bound_all,
                old_parent_dropped,
            )?
        {
            paired_old_to_new.insert(old_el, new_el);
            paired_new_to_old.insert(new_el, old_el);
            prematched_subs.insert(new_el, sub_match);
            kept_old_out.insert(old_el);
        }
    }

    // 1. Collect dropped old elements (skipping elements whose ancestor in this
    // group is already dropped; cross-group ancestor drops are pruned later in
    // `finalize_drops_with_moves` after all retained arms and moves are known).
    let mut dropped_old: EncodedSet<ElementId> = EncodedSet::new();
    let mut drops: Vec<Write> = Vec::new();
    for &old_el in old_elements {
        if paired_old_to_new.contains_key(&old_el) {
            continue;
        }
        dropped_old.insert(old_el);
        let ancestor_dropped = match old_t.elements.get(old_el.index()).map(|r| r.at) {
            Some(ElementAt::Under { element, .. }) => dropped_old.contains(&element),
            Some(ElementAt::Instance { .. } | ElementAt::Arm(_)) | None => false,
        };
        if !ancestor_dropped
            && let Some(root_id) = old_elem_ids.get(&old_el).and_then(|ids| ids.first()).copied()
        {
            drops.push(Write::Drop {
                at: engine_path.to_vec(),
                id: root_id,
                exit: None,
            });
        }
    }

    // 2. Assign live engine IDs for every element in `new_elements` (in tree order:
    // parents before children).
    let mut sub_matches: EncodedMap<ElementId, EncodedMap<u32, u32>> = EncodedMap::new();
    let mut created_elements: EncodedSet<ElementId> = EncodedSet::new();
    let mut created_sub_objects: EncodedMap<ElementId, EncodedSet<u32>> = EncodedMap::new();
    for &new_el in new_elements {
        let new_objs = new_t
            .element_objects_of(new_el)
            .ok_or_else(|| AdoptRefused::MachineRejected("missing new element objects".to_owned()))?;
        let new_row = new_t
            .elements
            .get(new_el.index())
            .ok_or_else(|| AdoptRefused::MachineRejected("missing new element row".to_owned()))?;
        if let Some(&old_el) = paired_new_to_old.get(&new_el) {
            let old_objs = old_t
                .element_objects_of(old_el)
                .ok_or_else(|| AdoptRefused::MachineRejected("missing old element objects".to_owned()))?;
            let old_ids = old_elem_ids
                .get(&old_el)
                .ok_or_else(|| AdoptRefused::MachineRejected("missing old live element IDs".to_owned()))?;
            let (new_to_old_pos, old_matched) = prematched_subs
                .remove(&new_el)
                .unwrap_or_else(|| match_element_sub_objects(old_objs, new_objs));

            // Drop unmatched old sub-objects (guaranteed independently droppable
            // by `match_element_in_place`; skip descendants of dropped sub-objects).
            let mut dropped_sub: EncodedSet<u32> = EncodedSet::new();
            for (old_pos, old_obj) in (0u32..).zip(old_objs).skip(1) {
                if old_matched.contains(&old_pos) {
                    continue;
                }
                dropped_sub.insert(old_pos);
                let parent_dropped = old_obj.parent.is_some_and(|p| dropped_sub.contains(&p));
                if !parent_dropped
                    && old_obj.parent.is_some()
                    && let Some(&sub_id) = old_ids.get(old_pos as usize)
                {
                    drops.push(Write::Drop {
                        at: engine_path.to_vec(),
                        id: sub_id,
                        exit: None,
                    });
                }
            }

            // Assign engine IDs for new_el's objects: parentless defs pool once
            // per artboard owner; matched objects keep old ID; new get fresh ID.
            let mut ids = Vec::with_capacity(new_objs.len());
            let mut fresh_subs = EncodedSet::new();
            for (new_pos, new_obj) in (0u32..).zip(new_objs) {
                if new_pos > 0 && new_obj.parent.is_none() {
                    let def_key = ElementObjectId(new_row.objects.start.saturating_add(new_pos));
                    if let Some(&pooled_id) = pooled_shared_defs.get(&def_key) {
                        ids.push(pooled_id);
                        pooled_skip_out.insert((new_el, new_pos));
                        continue;
                    }
                    if let Some(&old_pos) = new_to_old_pos.get(&new_pos)
                        && let Some(&kept_id) = old_ids.get(old_pos as usize)
                    {
                        ids.push(kept_id);
                        pooled_shared_defs.insert(def_key, kept_id);
                        shared_defs_out.push((def_key, kept_id));
                    } else if let Some(&preseeded_id) = preseeded_shared_defs.get(&def_key) {
                        ids.push(preseeded_id);
                        pooled_shared_defs.insert(def_key, preseeded_id);
                        pooled_skip_out.insert((new_el, new_pos));
                    } else {
                        let fresh_id = *engine_next_id;
                        *engine_next_id = fresh_id
                            .checked_add(1)
                            .ok_or_else(|| AdoptRefused::MachineRejected("object ID space exhausted".to_owned()))?;
                        ids.push(fresh_id);
                        fresh_subs.insert(new_pos);
                        new_obj_was_created.insert(fresh_id);
                        pooled_shared_defs.insert(def_key, fresh_id);
                        shared_defs_out.push((def_key, fresh_id));
                    }
                } else if let Some(&old_pos) = new_to_old_pos.get(&new_pos)
                    && let Some(&kept_id) = old_ids.get(old_pos as usize)
                {
                    ids.push(kept_id);
                } else {
                    let fresh_id = *engine_next_id;
                    *engine_next_id = fresh_id
                        .checked_add(1)
                        .ok_or_else(|| AdoptRefused::MachineRejected("object ID space exhausted".to_owned()))?;
                    ids.push(fresh_id);
                    fresh_subs.insert(new_pos);
                    new_obj_was_created.insert(fresh_id);
                }
            }
            new_elem_ids_out.insert(new_el, ids);
            sub_matches.insert(new_el, new_to_old_pos);
            if !fresh_subs.is_empty() {
                created_sub_objects.insert(new_el, fresh_subs);
            }
        } else {
            // Unpaired new element: allocate fresh strictly ascending engine IDs
            // (reusing pooled parentless defs per artboard owner).
            let mut ids = Vec::with_capacity(new_objs.len());
            for (new_pos, new_obj) in (0u32..).zip(new_objs) {
                if new_pos > 0 && new_obj.parent.is_none() {
                    let def_key = ElementObjectId(new_row.objects.start.saturating_add(new_pos));
                    if let Some(&pooled_id) = pooled_shared_defs.get(&def_key) {
                        ids.push(pooled_id);
                        pooled_skip_out.insert((new_el, new_pos));
                        continue;
                    }
                    if let Some(&preseeded_id) = preseeded_shared_defs.get(&def_key) {
                        ids.push(preseeded_id);
                        pooled_shared_defs.insert(def_key, preseeded_id);
                        pooled_skip_out.insert((new_el, new_pos));
                        continue;
                    }
                    let fresh_id = *engine_next_id;
                    *engine_next_id = fresh_id
                        .checked_add(1)
                        .ok_or_else(|| AdoptRefused::MachineRejected("object ID space exhausted".to_owned()))?;
                    ids.push(fresh_id);
                    new_obj_was_created.insert(fresh_id);
                    pooled_shared_defs.insert(def_key, fresh_id);
                    shared_defs_out.push((def_key, fresh_id));
                } else {
                    let fresh_id = *engine_next_id;
                    *engine_next_id = fresh_id
                        .checked_add(1)
                        .ok_or_else(|| AdoptRefused::MachineRejected("object ID space exhausted".to_owned()))?;
                    ids.push(fresh_id);
                    new_obj_was_created.insert(fresh_id);
                }
            }
            new_elem_ids_out.insert(new_el, ids);
            created_elements.insert(new_el);
        }
    }

    // Resolve target parent for newly created element roots in `new_elements`.
    let mut desired_parent: CompactMap<u64, ParentKey> = CompactMap::new();
    for &new_el in new_elements {
        if !created_elements.contains(&new_el) {
            continue;
        }
        let Some(root_id) = new_elem_ids_out.get(&new_el).and_then(|ids| ids.first()).copied() else {
            continue;
        };
        if let Some(parent_ref) = resolve_element_parent(new_plan, new_el, new_elem_ids_out, new_holder_ref) {
            desired_parent.insert(root_id, parent_ref);
        }
    }

    // 3. Emit `Create` writes (newly created elements AND newly created sub-objects)
    // and collect `SetId` writes. Element-root `after` anchors are filled in
    // tree-wide sibling order by `reconcile_tree_sibling_order`.
    let mut creates: Vec<Write> = Vec::new();
    let mut sets: Vec<Write> = Vec::new();

    for &new_el in new_elements {
        let new_objs = new_t
            .element_objects_of(new_el)
            .ok_or_else(|| AdoptRefused::MachineRejected("missing new element objects".to_owned()))?;
        let new_ids = new_elem_ids_out
            .get(&new_el)
            .ok_or_else(|| AdoptRefused::MachineRejected("missing assigned element IDs".to_owned()))?;

        if created_elements.contains(&new_el) {
            let root_id = *new_ids
                .first()
                .ok_or_else(|| AdoptRefused::MachineRejected("empty element object list".to_owned()))?;
            let target_parent = desired_parent
                .get(&root_id)
                .copied()
                .ok_or_else(|| AdoptRefused::MachineRejected("new element parent unresolved".to_owned()))?;
            created_root_ids_out.insert(root_id);

            let mut sub_last: EncodedMap<u32, u64> = EncodedMap::new();
            for (pos, obj) in (0u32..).zip(new_objs) {
                if pooled_skip_out.contains(&(new_el, pos)) {
                    continue;
                }
                let id = *new_ids
                    .get(pos as usize)
                    .ok_or_else(|| AdoptRefused::MachineRejected("missing object ID".to_owned()))?;
                let (parent, after) = if pos == 0 {
                    (Some(ObjectRef::from(target_parent)), None)
                } else if let Some(parent_pos) = obj.parent {
                    let parent_id = *new_ids
                        .get(parent_pos as usize)
                        .ok_or_else(|| AdoptRefused::MachineRejected("missing sub-object parent ID".to_owned()))?;
                    let prev = sub_last.insert(parent_pos, id);
                    (Some(ObjectRef::Id(parent_id)), prev.map(ObjectRef::Id))
                } else {
                    (None, None)
                };
                creates.push(Write::Create {
                    at: engine_path.to_vec(),
                    id,
                    kind: obj.kind,
                    parent,
                    after,
                });
                let constants = effective_constants(new_plan, new_el, pos, new_placing_arms, new_ids)?;
                for (property, value) in constants {
                    sets.push(Write::SetId {
                        at: engine_path.to_vec(),
                        id,
                        property,
                        value,
                    });
                }
            }
        } else if let Some(&old_el) = paired_new_to_old.get(&new_el) {
            let old_ids = old_elem_ids
                .get(&old_el)
                .ok_or_else(|| AdoptRefused::MachineRejected("missing old live element IDs".to_owned()))?;
            let pos_map = sub_matches.get(&new_el);
            let fresh_subs = created_sub_objects.get(&new_el);
            let mut sub_last: EncodedMap<u32, u64> = EncodedMap::new();

            for (new_pos, obj) in (0u32..).zip(new_objs) {
                if pooled_skip_out.contains(&(new_el, new_pos)) {
                    continue;
                }
                let id = *new_ids
                    .get(new_pos as usize)
                    .ok_or_else(|| AdoptRefused::MachineRejected("missing object ID".to_owned()))?;
                if fresh_subs.is_some_and(|s| s.contains(&new_pos)) {
                    let (parent, after) = if let Some(parent_pos) = obj.parent {
                        let parent_id = *new_ids
                            .get(parent_pos as usize)
                            .ok_or_else(|| AdoptRefused::MachineRejected("missing sub-object parent ID".to_owned()))?;
                        let prev = sub_last.insert(parent_pos, id);
                        (Some(ObjectRef::Id(parent_id)), prev.map(ObjectRef::Id))
                    } else {
                        (None, None)
                    };
                    creates.push(Write::Create {
                        at: engine_path.to_vec(),
                        id,
                        kind: obj.kind,
                        parent,
                        after,
                    });
                    let constants = effective_constants(new_plan, new_el, new_pos, new_placing_arms, new_ids)?;
                    for (property, value) in constants {
                        sets.push(Write::SetId {
                            at: engine_path.to_vec(),
                            id,
                            property,
                            value,
                        });
                    }
                } else if let Some(&old_pos) = pos_map.and_then(|m| m.get(&new_pos)) {
                    if let Some(parent_pos) = obj.parent {
                        sub_last.insert(parent_pos, id);
                    }
                    let old_consts = effective_constants(old_plan, old_el, old_pos, old_placing_arms, old_ids)?;
                    let new_consts = effective_constants(new_plan, new_el, new_pos, new_placing_arms, new_ids)?;
                    for (property, new_val) in new_consts {
                        // Skip properties actively driven by a binding in the new
                        // plan (Step 4's reactive pass will evaluate and emit `SetId`
                        // if needed), EXCEPT when an effective constant `site_constant`
                        // overrides the child's own binding (in which case Step 4
                        // suppresses the child's binding and this constant must win).
                        let new_site_const = matches!(
                            site_override_state(new_plan, new_placing_arms, new_el, new_pos, property),
                            SiteOverrideState::Constant(_)
                        );
                        if !new_site_const && new_bound.contains(&(new_el, new_pos, property)) {
                            continue;
                        }
                        let old_site_const = matches!(
                            site_override_state(old_plan, old_placing_arms, old_el, old_pos, property),
                            SiteOverrideState::Constant(_)
                        );
                        let was_bound = !old_site_const && old_bound.contains(&(old_el, old_pos, property));
                        let changed = was_bound || old_consts.get(&property) != Some(&new_val);
                        if changed {
                            sets.push(Write::SetId {
                                at: engine_path.to_vec(),
                                id,
                                property,
                                value: new_val,
                            });
                        }
                    }
                }
            }
        }
    }

    // Stage into `AdoptWrites` so `AdoptWrites::finish` emits:
    // End -> Create -> MoveId -> SetId -> Drop.
    writes_out.creates.extend(creates);
    writes_out.drops.extend(drops);
    writes_out.sets.extend(sets);
    Ok(())
}

type StepPathKey = String;

fn step_path_key(ep: &[Step]) -> StepPathKey {
    use core::fmt::Write as _;
    let mut out = String::new();
    for s in ep {
        let key_str = format!("{:?}", s.key);
        let _ = write!(out, "{}:{}:{};", s.region.0, key_str.len(), key_str);
    }
    out
}

/// Complete engine parent -> ordered child root IDs map for one mounted
/// component tree (merging `instance_content`, showing inline arms, and
/// placed `Use`/`If`/`Match`/`Children`/`For` subtrees into exact DOM/seat
/// order).
struct TreeChildOrder {
    /// Parents discovered in strict parent-before-child order so reparenting
    /// moves never introduce transient cycles.
    parent_keys: Vec<(StepPathKey, Vec<Step>, ParentKey)>,
    children: CompactMap<StepPathKey, EncodedMap<ParentKey, Vec<u64>>>,
    parent_of: CompactMap<StepPathKey, CompactMap<u64, ParentKey>>,
}

enum SeatedOrderItem {
    Element(ElementId),
    InlineArm(ArmId),
    PlacedNode(u32),
}

type TreeNodeInfo<'a> = (ComponentId, &'a ComponentView, &'a EncodedMap<ElementId, Vec<u64>>);
type SeatedElementsByHolder = EncodedMap<(Option<u32>, ObjectId), Vec<(Option<ObjectId>, u32, ElementId)>>;
type SeatedRegionsByHolder = EncodedMap<(Option<u32>, ObjectId), Vec<(usize, RegionId, Seat)>>;
type HolderResolver<'a> = &'a dyn Fn(ObjectId, &EncodedMap<ElementId, Vec<u64>>) -> Option<ObjectRef>;

struct TreeOrderCtx<'a> {
    plan: &'a Plan,
    root_comp: ComponentId,
    root_state: &'a ComponentView,
    nested: &'a [Nested],
    node_comps: &'a [Option<ComponentId>],
    root_elem_ids: &'a EncodedMap<ElementId, Vec<u64>>,
    node_elem_ids: &'a [EncodedMap<ElementId, Vec<u64>>],
    /// Direct children grouped by `(parent_node, region_id)` in `nested` order.
    region_children: EncodedMap<(Option<u32>, RegionId), Vec<u32>>,
    /// Static `ElementAt::Under { element, position }` children of each made
    /// element sub-object, scoped to its owning node.
    under_children: EncodedMap<(Option<u32>, ElementId, u32), Vec<ElementId>>,
    /// Seated `ElementAt::Instance { holder, seat }` elements indexed once by
    /// `(node, holder)` so holder traversal stays O(N log N) on flat trees.
    seated_elements_by_holder: SeatedElementsByHolder,
    /// Seated regions (`region.seat.is_some()`) indexed once by `(node, holder)`.
    seated_regions_by_holder: SeatedRegionsByHolder,
}

impl<'a> TreeOrderCtx<'a> {
    fn build(
        plan: &'a Plan,
        root_comp: ComponentId,
        root_state: &'a ComponentView,
        nested: &'a [Nested],
        node_comps: &'a [Option<ComponentId>],
        root_elem_ids: &'a EncodedMap<ElementId, Vec<u64>>,
        node_elem_ids: &'a [EncodedMap<ElementId, Vec<u64>>],
    ) -> Self {
        let t = plan.tables();
        let mut region_children: EncodedMap<(Option<u32>, RegionId), Vec<u32>> = EncodedMap::new();
        for (idx, node) in nested.iter().enumerate() {
            if let Ok(idx_u32) = u32::try_from(idx)
                && let Some(children) = region_children.get_or_default((node.parent, node.step.region))
            {
                children.push(idx_u32);
            }
        }
        let mut under_children: EncodedMap<(Option<u32>, ElementId, u32), Vec<ElementId>> = EncodedMap::new();
        let mut seated_elements_by_holder: SeatedElementsByHolder = EncodedMap::new();
        let mut seated_regions_by_holder: SeatedRegionsByHolder = EncodedMap::new();

        let mut index_node = |node_opt: Option<u32>, comp: ComponentId, elem_ids: &EncodedMap<ElementId, Vec<u64>>| {
            for el in elem_ids.keys() {
                if let Some(ElementAt::Under { element, position }) = t.elements.get(el.index()).map(|r| r.at)
                    && let Some(list) = under_children.get_or_default((node_opt, element, position))
                {
                    list.push(el);
                }
            }
            for &el in plan.instance_content(comp) {
                if elem_ids.contains_key(&el)
                    && let Some(ElementAt::Instance { holder, seat }) = t.elements.get(el.index()).map(|r| r.at)
                    && let Some(list) = seated_elements_by_holder.get_or_default((node_opt, holder))
                {
                    list.push((seat.after, seat.order, el));
                }
            }
            if let Some(comp_row) = t.components.get(comp.index())
                && let Some(regions) = t.regions_of(comp)
            {
                for (k, region) in regions.iter().enumerate() {
                    let Some(seat) = region.seat else { continue };
                    let Ok(k_u32) = u32::try_from(k) else { continue };
                    let region_id = RegionId(comp_row.regions.start.saturating_add(k_u32));
                    if let Some(list) = seated_regions_by_holder.get_or_default((node_opt, region.object)) {
                        list.push((k, region_id, seat));
                    }
                }
            }
        };
        index_node(None, root_comp, root_elem_ids);
        for (idx, ids) in node_elem_ids.iter().enumerate() {
            if let Ok(idx_u32) = u32::try_from(idx)
                && let Some(comp) = node_comps.get(idx).copied().flatten()
            {
                index_node(Some(idx_u32), comp, ids);
            }
        }
        Self {
            plan,
            root_comp,
            root_state,
            nested,
            node_comps,
            root_elem_ids,
            node_elem_ids,
            region_children,
            under_children,
            seated_elements_by_holder,
            seated_regions_by_holder,
        }
    }

    fn node_info(&self, node: Option<u32>) -> Option<TreeNodeInfo<'_>> {
        match node {
            None => Some((self.root_comp, self.root_state, self.root_elem_ids)),
            Some(i) => {
                let idx = usize::try_from(i).ok()?;
                let comp = self.node_comps.get(idx).copied().flatten()?;
                let state = &self.nested.get(idx)?.state;
                let ids = self.node_elem_ids.get(idx)?;
                Some((comp, state, ids))
            }
        }
    }

    fn walk_artboard_node(&self, node: Option<u32>, ep: &[Step], out: &mut TreeChildOrder) {
        let Some((comp, _, _)) = self.node_info(node) else {
            return;
        };
        let t = self.plan.tables();
        let ep_key = step_path_key(ep);
        let mut holders: EncodedSet<ObjectId> = EncodedSet::new();
        holders.insert(ObjectId(0));
        for &el in self.plan.instance_content(comp) {
            if let Some(ElementAt::Instance { holder, .. }) = t.elements.get(el.index()).map(|r| r.at)
                && self.plan.made_object(comp, holder).is_none()
            {
                holders.insert(holder);
            }
        }
        if let Some(regions) = t.regions_of(comp) {
            for region in regions {
                if self.plan.made_object(comp, region.object).is_none() {
                    holders.insert(region.object);
                }
            }
        }

        enum OrderTask {
            Holder {
                node: Option<u32>,
                holder: ObjectId,
                parent_key: ParentKey,
            },
            ElementSubObjects {
                node: Option<u32>,
                el: ElementId,
            },
        }
        enum InlineStep {
            Holder { node: Option<u32>, holder: ObjectId },
            Element { node: Option<u32>, el: ElementId },
            InlineArm { node: Option<u32>, arm_id: ArmId },
        }

        let mut queue: VecDeque<OrderTask> = VecDeque::new();
        let mut visited_holders: EncodedMap<(Option<u32>, ObjectId), EncodedSet<ParentKey>> = EncodedMap::new();
        for holder in holders {
            queue.push_back(OrderTask::Holder {
                node,
                holder,
                parent_key: ParentKey::File(holder.0),
            });
        }

        while let Some(task) = queue.pop_front() {
            match task {
                OrderTask::Holder {
                    node: root_node,
                    holder: root_holder,
                    parent_key,
                } => {
                    let is_new_holder = visited_holders
                        .get_or_default((root_node, root_holder))
                        .is_some_and(|seen| seen.insert(parent_key));
                    if !is_new_holder {
                        continue;
                    }
                    let mut inline_stack: Vec<InlineStep> = vec![InlineStep::Holder {
                        node: root_node,
                        holder: root_holder,
                    }];
                    let mut emitted_elements: Vec<(Option<u32>, ElementId)> = Vec::new();
                    let mut visited_inline: EncodedSet<(Option<u32>, ObjectId)> = EncodedSet::new();

                    while let Some(step) = inline_stack.pop() {
                        match step {
                            InlineStep::Element { node: n, el } => {
                                let Some((_, _, elem_ids)) = self.node_info(n) else {
                                    continue;
                                };
                                let Some(&root_id) = elem_ids.get(&el).and_then(|ids| ids.first()) else {
                                    continue;
                                };
                                let is_new_parent = out
                                    .children
                                    .get(ep_key.as_str())
                                    .and_then(|by_parent| by_parent.get(&parent_key))
                                    .is_none();
                                if is_new_parent {
                                    out.parent_keys.push((ep_key.clone(), ep.to_vec(), parent_key));
                                }
                                if let Some(by_parent) = out.children.get_or_default(ep_key.clone())
                                    && let Some(kids) = by_parent.get_or_default(parent_key)
                                {
                                    kids.push(root_id);
                                }
                                if let Some(by_id) = out.parent_of.get_or_default(ep_key.clone()) {
                                    by_id.insert(root_id, parent_key);
                                }
                                emitted_elements.push((n, el));
                            }
                            InlineStep::InlineArm { node: n, arm_id } => {
                                let Some((_, _, elem_ids)) = self.node_info(n) else {
                                    continue;
                                };
                                for &arm_el in self.plan.arm_content(arm_id) {
                                    if matches!(t.elements.get(arm_el.index()).map(|r| r.at), Some(ElementAt::Arm(_)))
                                        && let Some(&root_id) = elem_ids.get(&arm_el).and_then(|ids| ids.first())
                                    {
                                        let is_new_parent = out
                                            .children
                                            .get(ep_key.as_str())
                                            .and_then(|by_parent| by_parent.get(&parent_key))
                                            .is_none();
                                        if is_new_parent {
                                            out.parent_keys.push((ep_key.clone(), ep.to_vec(), parent_key));
                                        }
                                        if let Some(by_parent) = out.children.get_or_default(ep_key.clone())
                                            && let Some(kids) = by_parent.get_or_default(parent_key)
                                        {
                                            kids.push(root_id);
                                        }
                                        if let Some(by_id) = out.parent_of.get_or_default(ep_key.clone()) {
                                            by_id.insert(root_id, parent_key);
                                        }
                                        emitted_elements.push((n, arm_el));
                                    }
                                }
                            }
                            InlineStep::Holder { node: n, holder: h } => {
                                if !visited_inline.insert((n, h)) {
                                    continue;
                                }
                                let Some((c, st, _)) = self.node_info(n) else {
                                    continue;
                                };
                                let static_children: &[ElementId] = self
                                    .plan
                                    .made_object(c, h)
                                    .and_then(|(h_el, h_pos)| self.under_children.get(&(n, h_el, h_pos)))
                                    .map_or(&[], Vec::as_slice);

                                let mut seated_by_after: EncodedMap<Option<ObjectId>, Vec<(u32, SeatedOrderItem)>> =
                                    EncodedMap::new();
                                if let Some(seated_els) = self.seated_elements_by_holder.get(&(n, h)) {
                                    for &(after, order, el) in seated_els {
                                        if let Some(bucket) = seated_by_after.get_or_default(after) {
                                            bucket.push((order, SeatedOrderItem::Element(el)));
                                        }
                                    }
                                }
                                if let Some(seated_regs) = self.seated_regions_by_holder.get(&(n, h))
                                    && let Some(regions) = t.regions_of(c)
                                {
                                    for &(k, region_id, seat) in seated_regs {
                                        let Some(region) = regions.get(k) else { continue };
                                        if region.kind == RegionKind::For {
                                            if region
                                                .arms
                                                .nth(0)
                                                .and_then(|a| t.arms.get(a.index()))
                                                .is_some_and(|r| r.is_placed())
                                                && let Some(rows) = self.region_children.get(&(n, region_id))
                                            {
                                                for &row_idx in rows {
                                                    if let Some(bucket) = seated_by_after.get_or_default(seat.after) {
                                                        bucket.push((seat.order, SeatedOrderItem::PlacedNode(row_idx)));
                                                    }
                                                }
                                            }
                                            continue;
                                        }
                                        let Some(arm_pos) = st.showing.get(k).copied().flatten() else {
                                            continue;
                                        };
                                        if region.kind == RegionKind::Children {
                                            if let Some(children) = self.region_children.get(&(n, region_id)) {
                                                for &child_idx in children {
                                                    if self
                                                        .nested
                                                        .get(child_idx as usize)
                                                        .is_some_and(|cn| cn.step.key == Key::Arm(arm_pos))
                                                        && let Some(bucket) = seated_by_after.get_or_default(seat.after)
                                                    {
                                                        bucket.push((seat.order, SeatedOrderItem::PlacedNode(child_idx)));
                                                    }
                                                }
                                            }
                                            continue;
                                        }
                                        let Some(arm_id) = region.arms.nth(arm_pos) else { continue };
                                        let Some(arm_row) = t.arms.get(arm_id.index()) else { continue };
                                        if arm_row.is_created_object() {
                                            if let Some(bucket) = seated_by_after.get_or_default(seat.after) {
                                                bucket.push((seat.order, SeatedOrderItem::InlineArm(arm_id)));
                                            }
                                        } else if arm_row.is_placed()
                                            && let Some(children) = self.region_children.get(&(n, region_id))
                                        {
                                            for &child_idx in children {
                                                if self
                                                    .nested
                                                    .get(child_idx as usize)
                                                    .is_some_and(|cn| cn.step.key == Key::Arm(arm_pos))
                                                    && let Some(bucket) = seated_by_after.get_or_default(seat.after)
                                                {
                                                    bucket.push((seat.order, SeatedOrderItem::PlacedNode(child_idx)));
                                                }
                                            }
                                        }
                                    }
                                }
                                seated_by_after.for_each_mut(|_, items| {
                                    primer_plan::compact_sort::sort_by_key(items, |(order, _)| *order);
                                });

                                // Build ordered sequence of inline steps left-to-right, then push
                                // in reverse onto the LIFO stack so they pop in exact left-to-right order.
                                let mut ordered: Vec<InlineStep> = Vec::new();
                                let push_seated = |items: &[(u32, SeatedOrderItem)], ordered: &mut Vec<InlineStep>| {
                                    for (_, item) in items {
                                        match *item {
                                            SeatedOrderItem::Element(el) => {
                                                ordered.push(InlineStep::Element { node: n, el });
                                            }
                                            SeatedOrderItem::InlineArm(arm_id) => {
                                                ordered.push(InlineStep::InlineArm { node: n, arm_id });
                                            }
                                            SeatedOrderItem::PlacedNode(child_idx) => {
                                                ordered.push(InlineStep::Holder {
                                                    node: Some(child_idx),
                                                    holder: ObjectId(0),
                                                });
                                            }
                                        }
                                    }
                                };
                                if let Some(items) = seated_by_after.remove(&None) {
                                    push_seated(&items, &mut ordered);
                                }
                                for &u in static_children {
                                    ordered.push(InlineStep::Element { node: n, el: u });
                                    if let Some(u_obj) =
                                        t.element_objects_of(u).and_then(|objs| objs.first()).and_then(|o| o.object)
                                        && let Some(items) = seated_by_after.remove(&Some(u_obj))
                                    {
                                        push_seated(&items, &mut ordered);
                                    }
                                }
                                for items in seated_by_after.values() {
                                    push_seated(items, &mut ordered);
                                }
                                for s in ordered.into_iter().rev() {
                                    inline_stack.push(s);
                                }
                            }
                        }
                    }

                    // Enqueue every emitted element's sub-objects in strict parent-before-child BFS order.
                    for (child_node, child_el) in emitted_elements {
                        queue.push_back(OrderTask::ElementSubObjects {
                            node: child_node,
                            el: child_el,
                        });
                    }
                }
                OrderTask::ElementSubObjects { node: n, el } => {
                    let Some((_, _, elem_ids)) = self.node_info(n) else {
                        continue;
                    };
                    let Some(objs) = t.element_objects_of(el) else { continue };
                    let Some(ids) = elem_ids.get(&el) else { continue };
                    for (pos, obj) in (0u32..).zip(objs) {
                        let Some(&obj_id) = ids.get(pos as usize) else { continue };
                        if let Some(el_obj) = obj.object {
                            queue.push_back(OrderTask::Holder {
                                node: n,
                                holder: el_obj,
                                parent_key: ParentKey::Id(obj_id),
                            });
                        } else if let Some(under) = self.under_children.get(&(n, el, pos)) {
                            let sub_parent = ParentKey::Id(obj_id);
                            for &child_el in under {
                                if let Some(&root_id) = elem_ids.get(&child_el).and_then(|cids| cids.first()) {
                                    let is_new_parent = out
                                        .children
                                        .get(ep_key.as_str())
                                        .and_then(|by_parent| by_parent.get(&sub_parent))
                                        .is_none();
                                    if is_new_parent {
                                        out.parent_keys.push((ep_key.clone(), ep.to_vec(), sub_parent));
                                    }
                                    if let Some(by_parent) = out.children.get_or_default(ep_key.clone())
                                        && let Some(kids) = by_parent.get_or_default(sub_parent)
                                    {
                                        kids.push(root_id);
                                    }
                                    if let Some(by_id) = out.parent_of.get_or_default(ep_key.clone()) {
                                        by_id.insert(root_id, sub_parent);
                                    }
                                    queue.push_back(OrderTask::ElementSubObjects { node: n, el: child_el });
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Deduplicate `inst_writes.drops`, prune only drops genuinely covered by an
/// `exit: None` drop in the **post-move** tree (preserving drops inside
/// subtrees moved out of a dropped ancestor!), and stratify any surviving
/// drops whose **pre-batch** ancestry passed through an outer drop into
/// follow-up command batches so `Scene::validate_stream` never raises
/// `DropInsideDrop` or `DropTwice` and never leaks deleted descendants.
fn finalize_drops_with_moves(
    old_order: &TreeChildOrder,
    old_sub_object_root: &CompactMap<StepPathKey, CompactMap<u64, u64>>,
    inst_writes: &mut AdoptWrites,
) {
    if inst_writes.drops.is_empty() {
        return;
    }

    // 1. Deduplicate drops by `(engine_path, id)`, keeping the first entry
    //    (or preferring an exit-animated drop if both appear).
    let mut deduped: Vec<Write> = Vec::with_capacity(inst_writes.drops.len());
    let mut seen_idx: CompactMap<StepPathKey, CompactMap<u64, usize>> = CompactMap::new();
    for w in core::mem::take(&mut inst_writes.drops) {
        if let Write::Drop { ref at, id, ref exit } = w {
            let ep_key = step_path_key(at);
            if let Some(&pos) = seen_idx.get(ep_key.as_str()).and_then(|m| m.get(&id)) {
                if exit.is_some()
                    && let Some(slot) = deduped.get_mut(pos)
                {
                    *slot = w;
                }
                continue;
            }
            if let Some(by_id) = seen_idx.get_or_default(ep_key) {
                by_id.insert(id, deduped.len());
            }
        }
        deduped.push(w);
    }

    // 2. Build post-move parent map by applying `inst_writes.moves` on top of
    //    `old_order.parent_of`.
    let mut post_move_parent = old_order.parent_of.clone();
    for w in &inst_writes.moves {
        if let Write::MoveId { at, id, parent, .. } = w
            && let Some(by_id) = post_move_parent.get_or_default(step_path_key(at))
        {
            by_id.insert(*id, ParentKey::from(*parent));
        }
    }

    let mut dropped_roots: CompactMap<StepPathKey, CompactSet<u64>> = CompactMap::new();
    for w in &deduped {
        if let Write::Drop { at, id, .. } = w
            && let Some(set) = dropped_roots.get_or_default(step_path_key(at))
        {
            set.insert(*id);
        }
    }

    let has_ancestor_in = |parent_map: &CompactMap<StepPathKey, CompactMap<u64, ParentKey>>,
                           roots: &CompactMap<StepPathKey, CompactSet<u64>>,
                           ep_key: &str,
                           id: u64|
     -> bool {
        let Some(ep_roots) = roots.get(ep_key) else {
            return false;
        };
        let mut cur = id;
        if let Some(&owner_root) = old_sub_object_root.get(ep_key).and_then(|m| m.get(&cur)) {
            if ep_roots.contains(&owner_root) {
                return true;
            }
            cur = owner_root;
        }
        let Some(ep_parents) = parent_map.get(ep_key) else {
            return false;
        };
        let mut visited: CompactSet<u64> = CompactSet::new();
        while visited.insert(cur) {
            let Some(&parent_key) = ep_parents.get(&cur) else {
                break;
            };
            let ParentKey::Id(pid) = parent_key else {
                break;
            };
            if ep_roots.contains(&pid) {
                return true;
            }
            cur = pid;
        }
        false
    };

    // 3. Prune ONLY drops whose post-move ancestry reaches an `exit: None` drop.
    let mut surviving: Vec<Write> = Vec::with_capacity(deduped.len());
    for w in deduped {
        if let Write::Drop { ref at, id, .. } = w {
            let ep_key = step_path_key(at);
            if has_ancestor_in(&post_move_parent, &dropped_roots, ep_key.as_str(), id) {
                continue;
            }
        }
        surviving.push(w);
    }

    // 4. Stratify surviving drops into waves so no single batch contains both an
    //    outer drop (with or without exit animation) and another drop whose
    //    pre-batch ancestry passed through it (such as a deleted child inside a
    //    moved-out subtree), matching `Scene::validate_stream`'s `DropInsideDrop`.
    let mut remaining = surviving;
    let mut first_wave = true;
    while !remaining.is_empty() {
        let mut rem_roots: CompactMap<StepPathKey, CompactSet<u64>> = CompactMap::new();
        for w in &remaining {
            if let Write::Drop { at, id, .. } = w
                && let Some(set) = rem_roots.get_or_default(step_path_key(at))
            {
                set.insert(*id);
            }
        }
        let mut wave: Vec<Write> = Vec::new();
        let mut deferred: Vec<Write> = Vec::new();
        for w in remaining {
            if let Write::Drop { ref at, id, .. } = w {
                let ep_key = step_path_key(at);
                if has_ancestor_in(&old_order.parent_of, &rem_roots, ep_key.as_str(), id) {
                    deferred.push(w);
                    continue;
                }
            }
            wave.push(w);
        }
        // Guard against pathological cycles: if nothing was placed in `wave`,
        // flush all remaining drops into this wave.
        if wave.is_empty() {
            wave = deferred;
            deferred = Vec::new();
        }
        if first_wave {
            inst_writes.drops = wave;
            first_wave = false;
        } else {
            inst_writes.post_drop_batches.push(wave);
        }
        remaining = deferred;
    }
}

/// Build the live engine-space [`DropExit`] for dropping an old element that
/// already has a live exit animation definition cached in `old_exit_defs`.
fn drop_exit_for_old_element(
    old_plan: &Plan,
    old_el: ElementId,
    old_elem_ids: &EncodedMap<ElementId, Vec<u64>>,
    old_exit_defs: &[(ExitAnimationId, u64)],
    old_remap: &IdRemap,
) -> Option<DropExit> {
    let exit_id = old_plan.element_exit(old_el)?;
    let m_def_id = old_exit_defs
        .iter()
        .find(|&&(id, _)| id == exit_id)
        .map(|&(_, d)| d)?;
    let def_id = old_remap.to_engine(m_def_id);
    if def_id == 0 {
        return None;
    }
    let targets_rows = old_plan.tables().exit_targets_of(exit_id)?;
    let mut targets = Vec::with_capacity(targets_rows.len());
    for row in targets_rows {
        let target_id = old_elem_ids
            .get(&row.element)
            .and_then(|ids| ids.get(row.position as usize))
            .copied()?;
        targets.push(target_id);
    }
    Some(DropExit {
        definition: def_id,
        targets,
    })
}

/// Whether reconciling a showing inline arm `(old_arm_els -> new_arm_els)` in
/// Step 3 can preserve any live engine object or hosted child region; when
/// `false`, Step 3 drops `old_arm_els` (unless its holder was already dropped)
/// and leaves `showing[new_k] = None` so Step 4 creates `new_arm_els` only if
/// the arm's condition still evaluates to true (preventing transient
/// create-then-drop `DropNewObject` batches when a hidden arm is unpaired).
#[allow(clippy::too_many_arguments)]
fn inline_arm_has_live_continuity(
    old_plan: &Plan,
    old_comp: ComponentId,
    old_state: &ComponentView,
    old_arm_els: &[ElementId],
    old_elem_ids: &EncodedMap<ElementId, Vec<u64>>,
    old_placing_arms: &[ArmId],
    new_plan: &Plan,
    new_comp: ComponentId,
    new_arm_els: &[ElementId],
    new_placing_arms: &[ArmId],
    region_map: &EncodedMap<usize, usize>,
    pairs: &PairIndex,
    ended_motion_elements: &EncodedSet<ElementId>,
) -> Result<bool, AdoptRefused> {
    let old_t = old_plan.tables();
    let new_set: EncodedSet<ElementId> = new_arm_els.iter().copied().collect();
    let old_bound_all = bound_properties_in_component_with(old_plan, old_comp, old_placing_arms, true);
    let new_bound_all = bound_properties_in_component_with(new_plan, new_comp, new_placing_arms, true);

    let mut paired_in_arm: EncodedSet<ElementId> = EncodedSet::new();
    for &old_el in old_arm_els {
        if ended_motion_elements.contains(&old_el) {
            continue;
        }
        let old_parent_dropped = match old_t.elements.get(old_el.index()).map(|r| r.at) {
            Some(ElementAt::Under { element, .. }) => !paired_in_arm.contains(&element),
            Some(ElementAt::Instance { .. } | ElementAt::Arm(_)) | None => false,
        };
        if let Some(&new_el) = pairs.old_to_new.get(&old_el)
            && new_set.contains(&new_el)
            && match_element_in_place(
                old_plan,
                old_el,
                old_elem_ids,
                old_placing_arms,
                &old_bound_all,
                new_plan,
                new_el,
                new_placing_arms,
                &new_bound_all,
                old_parent_dropped,
            )?
            .is_some()
        {
            paired_in_arm.insert(old_el);
            return Ok(true);
        }
    }

    // Also preserve continuity when a migrated sub-region (nested `if`/component)
    // is hosted under one of `old_arm_els`.
    let old_arm_set: EncodedSet<ElementId> = old_arm_els.iter().copied().collect();
    if let Some(old_regions) = old_t.regions_of(old_comp) {
        for (other_k, other_reg) in old_regions.iter().enumerate() {
            if !region_map.contains_key(&other_k) {
                continue;
            }
            let showing_other = old_state.showing.get(other_k).copied().flatten().is_some();
            if showing_other
                && let Some((holder_el, _)) = old_plan.made_object(old_comp, other_reg.object)
                && old_arm_set.contains(&holder_el)
            {
                return Ok(true);
            }
        }
    }

    Ok(false)
}

fn collect_tree_child_orders(
    plan: &Plan,
    root_comp: ComponentId,
    root_state: &ComponentView,
    nested: &[Nested],
    node_comps: &[Option<ComponentId>],
    root_elem_ids: &EncodedMap<ElementId, Vec<u64>>,
    node_elem_ids: &[EncodedMap<ElementId, Vec<u64>>],
) -> TreeChildOrder {
    let ctx = TreeOrderCtx::build(
        plan,
        root_comp,
        root_state,
        nested,
        node_comps,
        root_elem_ids,
        node_elem_ids,
    );
    let mut out = TreeChildOrder {
        parent_keys: Vec::new(),
        children: CompactMap::new(),
        parent_of: CompactMap::new(),
    };
    ctx.walk_artboard_node(None, &[], &mut out);
    for idx in 0..nested.len() {
        let Ok(idx_u32) = u32::try_from(idx) else { continue };
        if !is_placed_node(plan, nested, Some(idx_u32)) {
            let ep = engine_path_in(plan, nested, Some(idx_u32));
            ctx.walk_artboard_node(Some(idx_u32), &ep, &mut out);
        }
    }
    out
}

/// Reconcile sibling order and reparenting across ALL mounted content groups
/// sharing each engine parent in one tree-wide pass:
///
/// 1. Compute each parent's stationary LIS over kept, non-reparented siblings.
/// 2. Patch `after` on every element-root `Write::Create` using only stationary
///    kept siblings and earlier creates (guaranteeing newly created elements
///    land in strictly increasing desired order and never require `MoveId`).
/// 3. Emit `Write::MoveId` in parent-before-child order ONLY for kept siblings
///    that were reparented or fall outside the stationary LIS (guaranteeing
///    zero `MoveNewObject`, zero `MoveTwice`, and zero transient cycles).
fn reconcile_tree_sibling_order(
    old_order: &TreeChildOrder,
    new_order: &TreeChildOrder,
    created_root_ids: &CompactSet<u64>,
    writes_out: &mut AdoptWrites,
) {
    let mut stationary_by_parent: CompactMap<StepPathKey, EncodedMap<ParentKey, CompactSet<u64>>> = CompactMap::new();
    let mut eligible_anchors: CompactMap<StepPathKey, EncodedMap<ParentKey, CompactSet<u64>>> = CompactMap::new();

    for (ep_key, _, parent_key) in &new_order.parent_keys {
        let Some(desired) = new_order.children.get(ep_key.as_str()).and_then(|m| m.get(parent_key)) else {
            continue;
        };
        let desired_pos: CompactMap<u64, usize> = desired.iter().enumerate().map(|(i, &id)| (id, i)).collect();
        let old_kids = old_order
            .children
            .get(ep_key.as_str())
            .and_then(|m| m.get(parent_key))
            .map_or(&[][..], Vec::as_slice);
        let old_parents = old_order.parent_of.get(ep_key.as_str());
        let new_parents = new_order.parent_of.get(ep_key.as_str());
        let mut kept_staying_positions: Vec<usize> = Vec::new();
        for &id in old_kids {
            if !created_root_ids.contains(&id)
                && old_parents.and_then(|m| m.get(&id)) == Some(parent_key)
                && new_parents.and_then(|m| m.get(&id)) == Some(parent_key)
                && let Some(&pos) = desired_pos.get(&id)
            {
                kept_staying_positions.push(pos);
            }
        }
        let stationary_pos = lis_elements(&kept_staying_positions);
        let mut stationary_ids = CompactSet::new();
        for pos in stationary_pos {
            if let Some(&id) = desired.get(pos) {
                stationary_ids.insert(id);
            }
        }
        if let Some(by_parent) = eligible_anchors.get_or_default(ep_key.clone()) {
            by_parent.insert(*parent_key, stationary_ids.clone());
        }
        if let Some(by_parent) = stationary_by_parent.get_or_default(ep_key.clone()) {
            by_parent.insert(*parent_key, stationary_ids);
        }
    }

    // Patch `after` on every newly created element root in batch create order.
    for write in &mut writes_out.creates {
        if let Write::Create {
            at,
            id,
            parent: Some(parent_ref),
            after,
            ..
        } = write
            && created_root_ids.contains(id)
        {
            let ep_key = step_path_key(at);
            let parent_key = ParentKey::from(*parent_ref);
            if let Some(desired) = new_order.children.get(ep_key.as_str()).and_then(|m| m.get(&parent_key))
                && let Some(pos) = desired.iter().position(|&x| x == *id)
                && let Some(by_parent) = eligible_anchors.get_or_default(ep_key)
                && let Some(eligible) = by_parent.get_or_default(parent_key)
            {
                let anchor = desired
                    .get(..pos)
                    .and_then(|prefix| prefix.iter().rev().find(|&&sib| eligible.contains(&sib)).copied());
                *after = anchor.map(ObjectRef::Id);
                eligible.insert(*id);
            }
        }
    }

    // Emit `MoveId` in strict parent-before-child order ONLY for kept
    // non-stationary or reparented element roots.
    for (ep_key, ep, parent_key) in &new_order.parent_keys {
        let Some(desired) = new_order.children.get(ep_key.as_str()).and_then(|m| m.get(parent_key)) else {
            continue;
        };
        let empty = CompactSet::new();
        let stationary = stationary_by_parent
            .get(ep_key.as_str())
            .and_then(|m| m.get(parent_key))
            .unwrap_or(&empty);
        for (pos, &id) in desired.iter().enumerate() {
            if created_root_ids.contains(&id) || stationary.contains(&id) {
                continue;
            }
            let after_id = pos.checked_sub(1).and_then(|p| desired.get(p).copied());
            writes_out.moves.push(Write::MoveId {
                at: ep.clone(),
                id,
                parent: ObjectRef::from(*parent_key),
                after: after_id.map(ObjectRef::Id),
            });
        }
    }
}

#[derive(PartialEq)]
enum SiteOverrideState {
    None,
    Constant(CommandValue),
    Dynamic,
}

fn site_override_state(
    plan: &Plan,
    placing_arms: &[ArmId],
    el: ElementId,
    pos: u32,
    property: u16,
) -> SiteOverrideState {
    if placing_arms.is_empty() {
        return SiteOverrideState::None;
    }
    let Some(root_idx) = plan.instance_root_index(el) else {
        return SiteOverrideState::None;
    };
    let t = plan.tables();
    let mut state = SiteOverrideState::None;
    for &arm in placing_arms {
        if !plan.site_overrides(arm, root_idx, pos, property) {
            continue;
        }
        let mut matched_const = None;
        if let Some(site) = t.site_constants_of(arm) {
            for SiteConstantRow { root, position, property: prop, value } in site {
                if *root == root_idx && *position == pos && *prop == property {
                    matched_const = engine_command_value(t, value, &[]).ok();
                }
            }
        }
        state = match matched_const {
            Some(cv) => SiteOverrideState::Constant(cv),
            None => SiteOverrideState::Dynamic,
        };
    }
    state
}

/// Match old bindings to new bindings so unchanged bindings on paired elements
/// preserve their `written` cache and emit zero redundant `SetId` writes, while
/// invalidating any binding whose effective use-site override (`site_constants`
/// or dynamic `site_targets`) changed between the old and new placement.
#[allow(clippy::too_many_arguments)]
fn preserve_written_bindings(
    old_plan: &Plan,
    old_comp: ComponentId,
    old_state: &ComponentView,
    old_elem_ids: &EncodedMap<ElementId, Vec<u64>>,
    old_placing_arms: &[ArmId],
    new_plan: &Plan,
    new_comp: ComponentId,
    new_elem_ids: &EncodedMap<ElementId, Vec<u64>>,
    new_placing_arms: &[ArmId],
    new_obj_was_created: &CompactSet<u64>,
) -> Vec<Option<Value>> {
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    let Some(new_comp_row) = new_t.components.get(new_comp.index()) else {
        return Vec::new();
    };
    let Some(new_bindings) = new_t.bindings_of(new_comp) else {
        return Vec::new();
    };
    let mut written = vec![None; new_bindings.len()];

    let Some(old_comp_row) = old_t.components.get(old_comp.index()) else {
        return written;
    };
    let Some(old_bindings) = old_t.bindings_of(old_comp) else {
        return written;
    };

    // Index old bindings by their resolved live engine `(id, property)` target signature,
    // along with each target's old use-site override state.
    let mut old_by_targets_entries: Vec<(Vec<(u64, u16)>, &Value)> = Vec::new();
    let mut old_site_overrides: EncodedMap<(u64, u16), SiteOverrideState> = EncodedMap::new();
    for (offset, old_b) in (0u32..).zip(old_bindings) {
        if old_b.when != When::Changes {
            continue;
        }
        let Some(Some(val)) = old_state.written.get(offset as usize) else {
            continue;
        };
        let bid = BindingId(old_comp_row.bindings.start.saturating_add(offset));
        let targets = old_t.binding_targets_of(bid);
        if targets.is_empty() {
            continue;
        }
        let mut sig: Option<Vec<(u64, u16)>> = Some(Vec::with_capacity(targets.len()));
        for target in targets {
            let Some(id) = old_elem_ids
                .get(&target.element)
                .and_then(|ids| ids.get(target.position as usize))
                .copied()
            else {
                sig = None;
                break;
            };
            let _ = old_site_overrides.get_or_insert_with((id, target.property), || {
                site_override_state(old_plan, old_placing_arms, target.element, target.position, target.property)
            });
            if let Some(vec) = sig.as_mut() {
                vec.push((id, target.property));
            }
        }
        if let Some(mut sig) = sig {
            primer_plan::compact_sort::sort_unstable(&mut sig);
            old_by_targets_entries.push((sig, val));
        }
    }
    // Reverse before `from_unsorted_vec` (which keeps the last duplicate) so
    // the first binding for each signature wins, matching `entry().or_insert`.
    old_by_targets_entries.reverse();
    let old_by_targets = SortedVecMap::from_unsorted_vec(old_by_targets_entries);

    for (offset, new_b) in (0u32..).zip(new_bindings) {
        if new_b.when != When::Changes {
            continue;
        }
        let bid = BindingId(new_comp_row.bindings.start.saturating_add(offset));
        let targets = new_t.binding_targets_of(bid);
        if targets.is_empty() {
            continue;
        }
        let mut sig: Option<Vec<(u64, u16)>> = Some(Vec::with_capacity(targets.len()));
        for target in targets {
            let Some(id) = new_elem_ids
                .get(&target.element)
                .and_then(|ids| ids.get(target.position as usize))
                .copied()
            else {
                sig = None;
                break;
            };
            if new_obj_was_created.contains(&id) {
                sig = None;
                break;
            }
            let old_ov = old_site_overrides
                .get(&(id, target.property))
                .unwrap_or(&SiteOverrideState::None);
            let new_ov = site_override_state(new_plan, new_placing_arms, target.element, target.position, target.property);
            if matches!(old_ov, SiteOverrideState::Dynamic)
                || matches!(new_ov, SiteOverrideState::Dynamic)
                || *old_ov != new_ov
            {
                sig = None;
                break;
            }
            if let Some(vec) = sig.as_mut() {
                vec.push((id, target.property));
            }
        }
        if let Some(mut sig) = sig {
            primer_plan::compact_sort::sort_unstable(&mut sig);
            if let Some(&val) = old_by_targets.get(&sig)
                && let Some(slot) = written.get_mut(offset as usize)
            {
                *slot = Some(val.clone());
            }
        }
    }
    written
}

/// Drop all live top-level elements of an unpaired or hiding old component
/// subtree (for a deleted or hidden `Use` / `For` / `If` / `Match` child
/// component), preserving cached `-primer-exit-animation` definitions when
/// `exit_ctx` is provided.
fn drop_old_subtree_elements(
    old_plan: &Plan,
    old_comp: ComponentId,
    old_state: &ComponentView,
    old_elem_ids: &EncodedMap<ElementId, Vec<u64>>,
    engine_path: &[Step],
    exit_ctx: Option<(&[(ExitAnimationId, u64)], &IdRemap)>,
    writes_out: &mut Vec<Write>,
) {
    let old_t = old_plan.tables();
    for &el in old_plan.instance_content(old_comp) {
        if matches!(old_t.elements.get(el.index()).map(|r| r.at), Some(ElementAt::Instance { .. }))
            && let Some(root_id) = old_elem_ids.get(&el).and_then(|ids| ids.first()).copied()
        {
            let exit = exit_ctx.and_then(|(exits, remap)| {
                drop_exit_for_old_element(old_plan, el, old_elem_ids, exits, remap)
            });
            writes_out.push(Write::Drop {
                at: engine_path.to_vec(),
                id: root_id,
                exit,
            });
        }
    }
    if let Some(regions) = old_t.regions_of(old_comp) {
        for (k, region) in regions.iter().enumerate() {
            let Some(arm_pos) = old_state.showing.get(k).copied().flatten() else {
                continue;
            };
            if matches!(region.kind, RegionKind::For | RegionKind::Children) {
                continue;
            }
            let Some(arm_id) = region.arms.nth(arm_pos) else { continue };
            if !old_t.arms.get(arm_id.index()).is_some_and(|r| r.is_created_object()) {
                continue;
            }
            // Only drop if the region's holder is NOT a made element of this
            // component (otherwise dropping the instance root already drops it).
            // Drop EVERY top-level `ElementAt::Arm(_)` root in the arm!
            if old_plan.made_object(old_comp, region.object).is_none() {
                for &arm_el in old_plan.arm_content(arm_id) {
                    if matches!(old_t.elements.get(arm_el.index()).map(|r| r.at), Some(ElementAt::Arm(_)))
                        && let Some(root_id) = old_elem_ids.get(&arm_el).and_then(|ids| ids.first()).copied()
                    {
                        let exit = exit_ctx.and_then(|(exits, remap)| {
                            drop_exit_for_old_element(old_plan, arm_el, old_elem_ids, exits, remap)
                        });
                        writes_out.push(Write::Drop {
                            at: engine_path.to_vec(),
                            id: root_id,
                            exit,
                        });
                    }
                }
            }
        }
    }
}

/// Reconcile a mounted component's showing inline created-object arms (and
/// non-component `.riv` object arms) in strict outer-before-inner topological
/// order, propagating `enclosing_mounted` and `enclosing_hiding` across nested
/// inline branches so inner arms beneath a newly hidden outer arm are never
/// reconciled against missing parents.
///
/// Returns the set of `new_comp` local region indices that are explicitly
/// hiding (own condition changed away from the previously showing arm, or
/// enclosed by a hiding outer inline arm), so placed children inside those
/// regions inherit hiding & exit-animation preservation.
#[allow(clippy::too_many_arguments)]
fn reconcile_inline_arms(
    old_plan: &Plan,
    old_comp: ComponentId,
    old_state: &ComponentView,
    old_elem_ids: &EncodedMap<ElementId, Vec<u64>>,
    old_placing: &[ArmId],
    old_exits: &[(ExitAnimationId, u64)],
    old_remap: &IdRemap,
    old_ep: &[Step],
    new_plan: &Plan,
    new_node: Option<u32>,
    new_comp: ComponentId,
    new_slots: &[Value],
    new_props: &[Value],
    new_placing: &[ArmId],
    new_ep: &[Step],
    new_holder_fn: HolderResolver<'_>,
    region_map: &EncodedMap<usize, usize>,
    pair_index: &PairIndex,
    ended_motion_elements: &EncodedSet<ElementId>,
    props_known: bool,
    env: &Environment,
    place: Place,
    ab_key: AbOwnerKey,
    ab_owner_node: Option<u32>,
    is_empty_surface: bool,
    engine_next: &mut u64,
    preseeded_shared_defs: &EncodedMap<ElementObjectId, u64>,
    pooled_shared_defs: &mut EncodedMap<AbOwnerKey, EncodedMap<ElementObjectId, u64>>,
    comp_showing: &mut [Option<u32>],
    comp_kept_old: &mut EncodedSet<ElementId>,
    new_comp_elem_ids: &mut EncodedMap<ElementId, Vec<u64>>,
    comp_created_objs: &mut CompactSet<u64>,
    all_created_root_ids: &mut CompactSet<u64>,
    live_exit_ids_by_ab: &mut EncodedMap<AbOwnerKey, EncodedMap<Option<u32>, EncodedSet<ExitAnimationId>>>,
    groups_for_inst: &mut Vec<AssignedContentGroup>,
    inst_writes: &mut AdoptWrites,
) -> Result<EncodedSet<usize>, AdoptRefused> {
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    let old_regions = old_t.regions_of(old_comp).unwrap_or(&[]);
    let new_regions = new_t.regions_of(new_comp).unwrap_or(&[]);
    let old_reg_start = old_t
        .components
        .get(old_comp.index())
        .map_or(0, |row| row.regions.start);
    let new_reg_start = new_t
        .components
        .get(new_comp.index())
        .map_or(0, |row| row.regions.start);

    // Process outer enclosing inline arms strictly before enclosed inner arms.
    let mut order: Vec<usize> = (0..old_regions.len()).collect();
    primer_plan::compact_sort::sort_by_key(&mut order, |&old_k| {
        let depth = region_map.get(&old_k).copied().map_or_else(
            || region_nesting_depth(old_plan, old_comp, old_k),
            |new_k| region_nesting_depth(new_plan, new_comp, new_k),
        );
        (depth, old_k)
    });

    let mut hiding_old_regions: EncodedSet<usize> = EncodedSet::new();
    let mut hiding_new_regions: EncodedSet<usize> = EncodedSet::new();

    for old_k in order {
        let Some(old_reg) = old_regions.get(old_k) else { continue };
        let Some(old_arm_pos) = old_state.showing.get(old_k).copied().flatten() else {
            continue;
        };
        if matches!(old_reg.kind, RegionKind::Use | RegionKind::For | RegionKind::Children) {
            continue;
        }
        let Some(old_arm_id) = old_reg.arms.nth(old_arm_pos) else { continue };
        let Some(old_arm_row) = old_t.arms.get(old_arm_id.index()) else { continue };
        let old_reg_id = RegionId(old_reg_start.saturating_add(u32::try_from(old_k).unwrap_or(0)));
        let matched_new_k = region_map.get(&old_k).copied();

        // Non-component `.riv` object arms (`!is_created_object() && Shows::Object`):
        // preserve `showing` only when enclosing arms stayed mounted and this arm
        // is not hiding, and propagate hiding to enclosed inner regions.
        if !old_arm_row.is_created_object() {
            if matches!(old_arm_row.shows, primer_plan::Shows::Object(_)) {
                let enclosing_old_hiding =
                    region_inside_hiding_arm(old_plan, old_comp, &hiding_old_regions, old_reg_id);
                let mut is_hiding = enclosing_old_hiding;
                if let Some(new_k) = matched_new_k
                    && let Some(new_reg) = new_regions.get(new_k)
                    && old_arm_pos < new_reg.arms.len
                    && new_reg
                        .arms
                        .nth(old_arm_pos)
                        .and_then(|a| new_t.arms.get(a.index()))
                        .is_some_and(|r| !r.is_created_object() && matches!(r.shows, primer_plan::Shows::Object(_)))
                {
                    let new_reg_id = RegionId(new_reg_start.saturating_add(u32::try_from(new_k).unwrap_or(0)));
                    let enclosing_mounted =
                        !region_inside_unmounted_arm_showing(new_plan, new_comp, comp_showing, new_reg_id);
                    let enclosing_new_hiding =
                        region_inside_hiding_arm(new_plan, new_comp, &hiding_new_regions, new_reg_id);
                    let own_hiding = props_known
                        && !enclosing_old_hiding
                        && !enclosing_new_hiding
                        && region_target_arm(new_plan, new_comp, new_slots, new_props, new_k, env, place)
                            .is_some_and(|target| target != Some(old_arm_pos));
                    is_hiding = enclosing_old_hiding || enclosing_new_hiding || own_hiding;
                    let stays_visible = enclosing_mounted && !is_hiding;
                    if stays_visible && let Some(slot) = comp_showing.get_mut(new_k) {
                        *slot = Some(old_arm_pos);
                    }
                }
                if is_hiding {
                    hiding_old_regions.insert(old_k);
                    if let Some(new_k) = matched_new_k {
                        hiding_new_regions.insert(new_k);
                    }
                }
            }
            continue;
        }

        let old_arm_els = old_plan.arm_content(old_arm_id);
        let matched_new = matched_new_k.and_then(|new_k| {
            let new_reg = new_regions.get(new_k)?;
            let new_arm_pos = (old_arm_pos < new_reg.arms.len).then_some(old_arm_pos)?;
            let new_arm_id = new_reg.arms.nth(new_arm_pos)?;
            new_t
                .arms
                .get(new_arm_id.index())
                .is_some_and(|r| r.is_created_object())
                .then_some((new_k, new_arm_pos, new_arm_id))
        });

        let enclosing_old_hiding = region_inside_hiding_arm(old_plan, old_comp, &hiding_old_regions, old_reg_id);
        let (arm_hiding, arm_can_reconcile) = if let Some((new_k, new_arm_pos, _)) = matched_new {
            let new_reg_id = RegionId(new_reg_start.saturating_add(u32::try_from(new_k).unwrap_or(0)));
            let enclosing_mounted = !region_inside_unmounted_arm_showing(new_plan, new_comp, comp_showing, new_reg_id);
            let enclosing_new_hiding = region_inside_hiding_arm(new_plan, new_comp, &hiding_new_regions, new_reg_id);
            let new_holder_mounted = new_regions.get(new_k).is_some_and(|new_reg| {
                new_plan
                    .made_object(new_comp, new_reg.object)
                    .is_none_or(|(h_el, _)| new_comp_elem_ids.contains_key(&h_el))
            });
            let own_hiding = props_known
                && !enclosing_old_hiding
                && !enclosing_new_hiding
                && region_target_arm(new_plan, new_comp, new_slots, new_props, new_k, env, place)
                    .is_some_and(|target| target != Some(new_arm_pos));
            let hiding = enclosing_old_hiding || enclosing_new_hiding || own_hiding;
            (hiding, enclosing_mounted && new_holder_mounted && !hiding)
        } else {
            (enclosing_old_hiding, false)
        };
        if arm_hiding {
            hiding_old_regions.insert(old_k);
            if let Some(new_k) = matched_new_k {
                hiding_new_regions.insert(new_k);
            }
        }

        let should_reconcile_arm = if arm_can_reconcile {
            match matched_new {
                Some((_, _, new_arm_id)) => inline_arm_has_live_continuity(
                    old_plan,
                    old_comp,
                    old_state,
                    old_arm_els,
                    old_elem_ids,
                    old_placing,
                    new_plan,
                    new_comp,
                    new_plan.arm_content(new_arm_id),
                    new_placing,
                    region_map,
                    pair_index,
                    ended_motion_elements,
                )?,
                None => false,
            }
        } else {
            false
        };

        if let Some((new_k, new_arm_pos, new_arm_id)) = matched_new.filter(|_| should_reconcile_arm) {
            if let Some(slot) = comp_showing.get_mut(new_k) {
                *slot = Some(new_arm_pos);
            }
            let new_arm_els = new_plan.arm_content(new_arm_id);
            let mut arm_shared_defs = Vec::new();
            let mut arm_pooled_skip = EncodedSet::new();
            let Some(ab_pool) = pooled_shared_defs.get_or_default(ab_key) else {
                return Err(AdoptRefused::MachineRejected("shared def pool capacity exceeded".to_owned()));
            };
            reconcile_content_elements(
                old_plan,
                old_comp,
                old_arm_els,
                old_elem_ids,
                old_placing,
                new_plan,
                new_comp,
                new_arm_els,
                new_placing,
                new_holder_fn,
                pair_index,
                ended_motion_elements,
                new_ep,
                engine_next,
                preseeded_shared_defs,
                ab_pool,
                comp_kept_old,
                new_comp_elem_ids,
                &mut arm_pooled_skip,
                comp_created_objs,
                all_created_root_ids,
                &mut arm_shared_defs,
                inst_writes,
            )?;
            let exit_node = if is_empty_surface { None } else { ab_owner_node };
            if let Some(by_node) = live_exit_ids_by_ab.get_or_default(ab_key)
                && let Some(ab_exits) = by_node.get_or_default(exit_node)
            {
                for &el in new_arm_els {
                    if let Some(exit_id) = new_plan.element_exit(el) {
                        ab_exits.insert(exit_id);
                    }
                }
            }
            groups_for_inst.push(AssignedContentGroup {
                node: new_node,
                region_k: Some(new_k),
                ab_owner_node,
                live_ids: build_group_live_ids(new_arm_els, new_comp_elem_ids, &arm_pooled_skip),
                shared_defs: arm_shared_defs,
            });
        } else {
            // Unpaired or hiding showing arm: always stage drops for top-level
            // `ElementAt::Arm(_)` roots (playing any live cached exit animation
            // when hiding). Redundant drops covered by a dropped ancestor are
            // pruned cleanly in `finalize_drops_with_moves` once all retained
            // arms and moves are known.
            for &arm_el in old_arm_els {
                if matches!(old_t.elements.get(arm_el.index()).map(|r| r.at), Some(ElementAt::Arm(_)))
                    && let Some(root_id) = old_elem_ids.get(&arm_el).and_then(|ids| ids.first()).copied()
                {
                    let exit = if arm_hiding {
                        drop_exit_for_old_element(old_plan, arm_el, old_elem_ids, old_exits, old_remap)
                    } else {
                        None
                    };
                    inst_writes.drops.push(Write::Drop {
                        at: old_ep.to_vec(),
                        id: root_id,
                        exit,
                    });
                }
            }
        }
    }

    Ok(hiding_new_regions)
}

/// Collect every old element in `old_comp` targeted by an active ended motion,
/// follow motion, or carry easing whose animation is NOT identically preserved
/// on the paired element in `new_comp`. Recreating those elements restores all
/// animated properties to their schema defaults / new constants / bindings
/// instead of leaving mid-animation values stuck after `Write::End`.
#[allow(clippy::too_many_arguments)]
fn collect_ended_motion_elements(
    old_plan: &Plan,
    old_comp: ComponentId,
    old_state: &ComponentView,
    old_elem_ids: &EncodedMap<ElementId, Vec<u64>>,
    old_remap: &IdRemap,
    new_plan: &Plan,
    new_comp: ComponentId,
    pair_index: &PairIndex,
) -> EncodedSet<ElementId> {
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    let mut dirty: EncodedSet<ElementId> = EncodedSet::new();

    let old_first_motion = old_t.motions.partition_point(|row| row.component < old_comp);
    let new_first_motion = new_t.motions.partition_point(|row| row.component < new_comp);
    let old_motions = old_t.motions_of(old_comp);
    let new_motions = new_t.motions_of(new_comp);
    for (idx, _) in old_motions.iter().enumerate() {
        let Some(lm) = old_state.live_motions.get(idx).and_then(|o| o.as_ref()) else {
            continue;
        };
        if lm.motion == 0 {
            continue;
        }
        let Ok(old_mid_u32) = u32::try_from(old_first_motion.saturating_add(idx)) else {
            continue;
        };
        let old_mid = MotionId(old_mid_u32);
        let Some(old_targets) = old_t.motion_targets_of(old_mid) else {
            continue;
        };
        let preserved = new_motions.iter().enumerate().any(|(new_idx, _)| {
            let Ok(new_mid_u32) = u32::try_from(new_first_motion.saturating_add(new_idx)) else {
                return false;
            };
            let new_mid = MotionId(new_mid_u32);
            if !motion_def_matches(old_t, old_mid, new_t, new_mid) {
                return false;
            }
            let Some(new_targets) = new_t.motion_targets_of(new_mid) else {
                return false;
            };
            if old_targets.len() != new_targets.len() {
                return false;
            }
            old_targets.iter().zip(new_targets).all(|(ot, nt)| match (ot.target, nt.target) {
                (
                    MotionTarget::Made { element: oe, position: op },
                    MotionTarget::Made { element: ne, position: np },
                ) => {
                    pair_index.old_to_new.get(&oe) == Some(&ne)
                        && old_t
                            .element_objects_of(oe)
                            .and_then(|objs| objs.get(op as usize))
                            .map(|o| o.kind)
                            == new_t
                                .element_objects_of(ne)
                                .and_then(|objs| objs.get(np as usize))
                                .map(|o| o.kind)
                }
                (MotionTarget::File(of), MotionTarget::File(nf)) => of == nf,
                (MotionTarget::Part(op), MotionTarget::Part(np)) => op == np,
                _ => false,
            })
        });
        if !preserved {
            for target_row in old_targets {
                if let MotionTarget::Made { element, .. } = target_row.target {
                    dirty.insert(element);
                }
            }
        }
    }

    let old_first_follow = old_t.follows.partition_point(|row| row.component < old_comp);
    let new_first_follow = new_t.follows.partition_point(|row| row.component < new_comp);
    let old_follows = old_t.follows_of(old_comp);
    let new_follows = new_t.follows_of(new_comp);
    for (idx, _) in old_follows.iter().enumerate() {
        let Some((motion, _)) = old_state.follow_motions.get(idx).copied().flatten() else {
            continue;
        };
        if motion == 0 {
            continue;
        }
        let Ok(old_fid_u32) = u32::try_from(old_first_follow.saturating_add(idx)) else {
            continue;
        };
        let old_fid = FollowId(old_fid_u32);
        let Some(old_targets) = old_t.follow_targets_of(old_fid) else {
            continue;
        };
        let preserved = new_follows.iter().enumerate().any(|(new_idx, _)| {
            let Ok(new_fid_u32) = u32::try_from(new_first_follow.saturating_add(new_idx)) else {
                return false;
            };
            let new_fid = FollowId(new_fid_u32);
            if !follow_def_matches(old_t, old_fid, new_t, new_fid) {
                return false;
            }
            let Some(new_targets) = new_t.follow_targets_of(new_fid) else {
                return false;
            };
            if old_targets.len() != new_targets.len() {
                return false;
            }
            old_targets.iter().zip(new_targets).all(|(ot, nt)| match (ot.target, nt.target) {
                (
                    FollowRef::Made { element: oe, position: op },
                    FollowRef::Made { element: ne, position: np },
                ) => {
                    pair_index.old_to_new.get(&oe) == Some(&ne)
                        && old_t
                            .element_objects_of(oe)
                            .and_then(|objs| objs.get(op as usize))
                            .map(|o| o.kind)
                            == new_t
                                .element_objects_of(ne)
                                .and_then(|objs| objs.get(np as usize))
                                .map(|o| o.kind)
                }
                (FollowRef::File(of), FollowRef::File(nf)) => of == nf,
                (FollowRef::Presentation, FollowRef::Presentation) => true,
                _ => false,
            })
        });
        if !preserved {
            for target_row in old_targets {
                if let FollowRef::Made { element, .. } = target_row.target {
                    dirty.insert(element);
                }
            }
        }
    }

    if let Some(ce) = &old_state.carry_easing
        && ce.motion != 0
    {
        let carry_targets: CompactSet<u64> = ce
            .tracks
            .iter()
            .map(|tr| old_remap.to_engine(tr.target))
            .collect();
        for (el, ids) in old_elem_ids.iter() {
            if ids.iter().any(|id| carry_targets.contains(id)) {
                dirty.insert(el);
            }
        }
    }

    dirty
}

/// Emit `Write::End` for any active live motions, follow motions, or carry
/// easing on `old_state` before adopting the new plan.
fn stop_old_motions(old_state: &ComponentView, old_remap: &IdRemap, engine_path: &[Step], writes_out: &mut Vec<Write>) {
    for lm in old_state.live_motions.iter().flatten() {
        let LiveMotion { motion, .. } = lm;
        if *motion != 0 {
            writes_out.push(Write::End {
                at: engine_path.to_vec(),
                motion: old_remap.to_engine(*motion),
            });
        }
    }
    for fm in old_state.follow_motions.iter().flatten() {
        let (motion, _) = *fm;
        if motion != 0 {
            writes_out.push(Write::End {
                at: engine_path.to_vec(),
                motion: old_remap.to_engine(motion),
            });
        }
    }
    if let Some(ce) = &old_state.carry_easing
        && ce.motion != 0
    {
        writes_out.push(Write::End {
            at: engine_path.to_vec(),
            motion: old_remap.to_engine(ce.motion),
        });
    }
}

/// Build `AssignedContentGroup::live_ids` for `elements`, placing `None` for
/// any non-owning pooled `shared_def` slot so `IdRemap` maps each live engine
/// ID to at most one canonical machine ID.
fn build_group_live_ids(
    elements: &[ElementId],
    elem_ids: &EncodedMap<ElementId, Vec<u64>>,
    pooled_skip: &EncodedSet<(ElementId, u32)>,
) -> Vec<Option<u64>> {
    let mut live_ids = Vec::new();
    for &el in elements {
        if let Some(ids) = elem_ids.get(&el) {
            for (pos, &id) in (0u32..).zip(ids) {
                if pooled_skip.contains(&(el, pos)) {
                    live_ids.push(None);
                } else {
                    live_ids.push(Some(id));
                }
            }
        }
    }
    live_ids
}

/// Seed [`nux_scene_driver::Fields`] for every live `input` in `final_view`
/// (including unchanged paired inputs whose bindings did not re-emit a write in
/// Step 4), then mark them applied so their baseline matches what is already on
/// screen before Step 4's reactive writes layer on top.
fn seed_live_fields(
    plan: &Plan,
    new_stack: &[OnStack],
    final_view: &View,
    fields: &mut nux_scene_driver::Fields,
) {
    const TEXT_INPUT_TYPE_KEY: u16 = 569;
    const TEXT_INPUT_TEXT_PROPERTY_KEY: u16 = 817;

    let t = plan.tables();

    let current_text_for = |comp: ComponentId, state: &ComponentView, obj: ObjectId, el: Option<(ElementId, u32)>| -> String {
        if let Some(bindings) = t.bindings_of(comp) {
            for (offset, b) in bindings.iter().enumerate() {
                if b.when == When::Changes
                    && b.object == obj
                    && t.string(b.key) == Some("value")
                    && let Some(Some(Value::Text(text))) = state.written.get(offset)
                {
                    return text.clone();
                }
            }
        }
        if let Some((el_id, field_pos)) = el
            && let Some(row) = t.elements.get(el_id.index())
            && let Some(consts) = t.constants_of(row.objects.start.saturating_add(field_pos))
        {
            for c in consts {
                if c.property == TEXT_INPUT_TEXT_PROPERTY_KEY
                    && let EngineValue::Text(sid) = c.value
                    && let Some(text) = t.string(sid)
                {
                    return text.to_owned();
                }
            }
        }
        String::new()
    };

    let collect_node_seeds = |comp: ComponentId,
                              state: &ComponentView,
                              out: &mut Vec<Write>| {
        let mut scan_element = |el: ElementId, first: u64| {
            let Some(objs) = t.element_objects_of(el) else { return };
            let Some(obj) = objs.first().and_then(|o| o.object) else { return };
            let Some(field_pos_usize) = objs.iter().position(|o| o.kind == TEXT_INPUT_TYPE_KEY) else {
                return;
            };
            let Ok(field_pos) = u32::try_from(field_pos_usize) else { return };
            let Some(field_id) = first.checked_add(u64::from(field_pos)) else { return };
            let text = current_text_for(comp, state, obj, Some((el, field_pos)));
            out.push(Write::SetId {
                at: Vec::new(),
                id: field_id,
                property: TEXT_INPUT_TEXT_PROPERTY_KEY,
                value: CommandValue::Text(text),
            });
        };

        if let Some(base) = state.made_with {
            for &el in plan.instance_content(comp) {
                if let Some(before) = plan.instance_place(el)
                    && let Some(first) = base.checked_add(before)
                {
                    scan_element(el, first);
                }
            }
        }
        if let Some(regions) = t.regions_of(comp) {
            for (k, region) in regions.iter().enumerate() {
                let Some(arm_pos) = state.showing.get(k).copied().flatten() else {
                    continue;
                };
                let Some(base) = state.made.get(k).copied().flatten() else {
                    continue;
                };
                let Some(arm) = region.arms.nth(arm_pos) else { continue };
                for &el in plan.arm_content(arm) {
                    if let Some((_, before)) = plan.element_place(el)
                        && let Some(first) = base.checked_add(before)
                    {
                        scan_element(el, first);
                    }
                }
            }
        }
    };

    for entry in new_stack {
        let Some(iv) = final_view.of(entry.instance) else {
            continue;
        };
        let Some(root_comp) = nux_scene_driver::Stacked::component(entry, t) else {
            continue;
        };
        let mut seed_writes: Vec<Write> = Vec::new();
        if let Some(root_state) = iv.state.as_ref() {
            collect_node_seeds(root_comp, root_state, &mut seed_writes);
        }

        struct NodeInfo {
            slot: Option<(ComponentId, Option<u32>)>,
        }
        let mut nodes: Vec<Option<NodeInfo>> = Vec::with_capacity(iv.nested.len());
        for nested in &iv.nested {
            let parent_slot = match nested.parent {
                None => None,
                Some(p) => match nodes.get(p as usize).and_then(Option::as_ref) {
                    Some(info) => info.slot,
                    None => {
                        nodes.push(None);
                        continue;
                    }
                },
            };
            let Some(region) = t.regions.get(nested.step.region.index()) else {
                nodes.push(None);
                continue;
            };
            let (comp, my_slot) = if region.kind == RegionKind::Children {
                let Some((slot_comp, caller)) = parent_slot else {
                    nodes.push(None);
                    continue;
                };
                let next_slot = caller
                    .and_then(|c| nodes.get(c as usize).and_then(Option::as_ref))
                    .and_then(|info| info.slot);
                (slot_comp, next_slot)
            } else {
                let arm_pos = match nested.step.key {
                    Key::Arm(a) => a,
                    Key::Row(_) => 0,
                };
                let arm_row = region.arms.nth(arm_pos).and_then(|a| t.arms.get(a.index()));
                let comp = arm_row.and_then(|a| match a.shows {
                    primer_plan::Shows::Component { component, .. } => Some(component),
                    primer_plan::Shows::Object(_) => None,
                });
                let Some(comp) = comp else {
                    nodes.push(None);
                    continue;
                };
                let next_slot = arm_row.and_then(|a| a.slot).map(|fill| (fill.component, nested.parent));
                (comp, next_slot)
            };
            collect_node_seeds(comp, &nested.state, &mut seed_writes);
            nodes.push(Some(NodeInfo { slot: my_slot }));
        }

        if !seed_writes.is_empty() {
            fields.surface_written(plan, final_view, root_comp, entry.instance, &seed_writes);
            fields.applied(entry.instance);
        }
    }
}

fn filter_valid_props(t: &Tables, component: ComponentId, props: &[(u32, Value)]) -> Result<Vec<(u32, Value)>, AdoptRefused> {
    let prop_rows = t
        .props_of(component)
        .ok_or_else(|| AdoptRefused::MissingComponent("component props missing".to_owned()))?;
    let mut valid = Vec::with_capacity(props.len());
    for (pos, val) in props {
        let Some(idx) = usize::try_from(*pos).ok() else {
            continue;
        };
        let Some(row) = prop_rows.get(idx) else {
            continue;
        };
        let fits = match row.ty {
            PropType::Value(ty) => t.fits(val, ty),
            PropType::Action(_) => *val == Value::None,
        };
        if fits {
            valid.push((*pos, val.clone()));
        }
    }
    Ok(valid)
}

fn filter_valid_own(t: &Tables, component: ComponentId, own: &[(u32, Value)]) -> Result<Vec<(u32, Value)>, AdoptRefused> {
    let slot_rows = t
        .component_slots_of(component)
        .ok_or_else(|| AdoptRefused::MissingComponent("component slots missing".to_owned()))?;
    let mut valid = Vec::with_capacity(own.len());
    for (pos, val) in own {
        let Some(idx) = usize::try_from(*pos).ok() else {
            continue;
        };
        let Some(row) = slot_rows.get(idx) else {
            continue;
        };
        if t.fits(val, row.ty) {
            valid.push((*pos, val.clone()));
        }
    }
    Ok(valid)
}

/// Parentless animation and shared definition caches collected from the old
/// artboard owner before reconciliation.
#[derive(Clone, Default)]
struct OldAbDefs {
    shared_defs: Vec<(ElementObjectId, u64)>,
    exit_defs: Vec<(ExitAnimationId, u64)>,
    follow_defs: Vec<(FollowId, u64)>,
    motion_defs: Vec<(MotionId, u64)>,
}

/// Parentless animation definitions retained (or ensured for live elements) on
/// one artboard owner during reconciliation, carrying engine IDs and full
/// part-range lengths so [`assign_page_groups`] reserves their ranges and
/// preserves identity mapping.
#[derive(Clone, Default)]
struct RetainedAbDefs {
    ab_owner_node: Option<u32>,
    /// Parentless trailing element definition objects (e.g. transition
    /// interpolators) retained across hidden/unmounted arms: `(new_def_key, engine_id)`.
    shared_defs: Vec<(ElementObjectId, u64)>,
    /// `(new_exit_id, engine_def_id, engine_base, part_count)`
    exit_defs: Vec<(ExitAnimationId, u64, u64, u64)>,
    /// `(new_follow_id, engine_anim_id, engine_base, part_count)`
    follow_defs: Vec<(FollowId, u64, u64, u64)>,
    /// `(new_motion_id, engine_def_base, part_count)`
    motion_defs: Vec<(MotionId, u64, u64)>,
}

fn shared_def_matches(
    old_t: &Tables,
    old_def: ElementObjectId,
    new_t: &Tables,
    new_def: ElementObjectId,
) -> bool {
    let (Some(old_obj), Some(new_obj)) = (
        old_t.element_objects.get(old_def.0 as usize),
        new_t.element_objects.get(new_def.0 as usize),
    ) else {
        return false;
    };
    if old_obj.parent.is_some() || new_obj.parent.is_some() || old_obj.kind != new_obj.kind {
        return false;
    }
    let (Some(old_consts), Some(new_consts)) = (
        old_t.constants_of(old_def.0),
        new_t.constants_of(new_def.0),
    ) else {
        return false;
    };
    if old_consts.len() != new_consts.len() {
        return false;
    }
    for (oc, nc) in old_consts.iter().zip(new_consts) {
        if oc.property != nc.property {
            return false;
        }
        if matches!(oc.value, EngineValue::Object(_)) || matches!(nc.value, EngineValue::Object(_)) {
            return false;
        }
        let (Ok(ov), Ok(nv)) = (
            engine_command_value(old_t, &oc.value, &[]),
            engine_command_value(new_t, &nc.value, &[]),
        ) else {
            return false;
        };
        if ov != nv {
            return false;
        }
    }
    true
}

/// Resolve a parentless definition constant (`exit_constants`, `follow_constants`,
/// `motion_constants`) relative to `def_base`. Passing `def_base = 0` yields a
/// canonical value suitable for structural equality comparison across plans.
fn def_command_value(t: &Tables, value: &EngineValue, def_base: u64) -> Result<CommandValue, AdoptRefused> {
    match value {
        EngineValue::Object(pos) => def_base
            .checked_add(u64::from(*pos))
            .map(CommandValue::Id)
            .ok_or_else(|| AdoptRefused::MachineRejected("definition object ID overflow".to_owned())),
        other => engine_command_value(t, other, &[]),
    }
}

fn def_constants_equal(old_t: &Tables, old_consts: &[ConstantRow], new_t: &Tables, new_consts: &[ConstantRow]) -> bool {
    if old_consts.len() != new_consts.len() {
        return false;
    }
    for (oc, nc) in old_consts.iter().zip(new_consts) {
        if oc.property != nc.property {
            return false;
        }
        let (Ok(ov), Ok(nv)) = (def_command_value(old_t, &oc.value, 0), def_command_value(new_t, &nc.value, 0)) else {
            return false;
        };
        if ov != nv {
            return false;
        }
    }
    true
}

fn exit_def_matches(old_t: &Tables, old_exit: ExitAnimationId, new_t: &Tables, new_exit: ExitAnimationId) -> bool {
    let (Some(old_row), Some(new_row)) = (
        old_t.exit_animations.get(old_exit.index()),
        new_t.exit_animations.get(new_exit.index()),
    ) else {
        return false;
    };
    if old_row.definition != new_row.definition || old_row.objects.len != new_row.objects.len {
        return false;
    }
    let (Some(old_objs), Some(new_objs)) = (old_t.exit_objects_of(old_exit), new_t.exit_objects_of(new_exit)) else {
        return false;
    };
    for (pos, (oo, no)) in (0u32..).zip(old_objs.iter().zip(new_objs)) {
        if oo.kind != no.kind {
            return false;
        }
        let old_num = old_row.objects.start.saturating_add(pos);
        let new_num = new_row.objects.start.saturating_add(pos);
        let (Some(oc), Some(nc)) = (old_t.exit_constants_of(old_num), new_t.exit_constants_of(new_num)) else {
            return false;
        };
        if !def_constants_equal(old_t, oc, new_t, nc) {
            return false;
        }
    }
    true
}

fn follow_def_matches(old_t: &Tables, old_follow: FollowId, new_t: &Tables, new_follow: FollowId) -> bool {
    let (Some(old_row), Some(new_row)) = (
        old_t.follows.get(old_follow.index()),
        new_t.follows.get(new_follow.index()),
    ) else {
        return false;
    };
    if old_row.animation != new_row.animation || old_row.parts.len != new_row.parts.len {
        return false;
    }
    let (Some(old_parts), Some(new_parts)) = (old_t.follow_parts_of(old_follow), new_t.follow_parts_of(new_follow)) else {
        return false;
    };
    for (pos, (op, np)) in (0u32..).zip(old_parts.iter().zip(new_parts)) {
        if op.kind != np.kind {
            return false;
        }
        let old_pid = FollowPartId(old_row.parts.start.saturating_add(pos));
        let new_pid = FollowPartId(new_row.parts.start.saturating_add(pos));
        let (Some(oc), Some(nc)) = (old_t.follow_constants_of(old_pid), new_t.follow_constants_of(new_pid)) else {
            return false;
        };
        if !def_constants_equal(old_t, oc, new_t, nc) {
            return false;
        }
    }
    true
}

fn motion_def_matches(old_t: &Tables, old_motion: MotionId, new_t: &Tables, new_motion: MotionId) -> bool {
    let (Some(old_row), Some(new_row)) = (
        old_t.motions.get(old_motion.index()),
        new_t.motions.get(new_motion.index()),
    ) else {
        return false;
    };
    if old_row.definition != new_row.definition
        || old_row.has_events != new_row.has_events
        || old_row.parts.len != new_row.parts.len
    {
        return false;
    }
    let (Some(old_parts), Some(new_parts)) = (old_t.motion_parts_of(old_motion), new_t.motion_parts_of(new_motion)) else {
        return false;
    };
    for (pos, (op, np)) in (0u32..).zip(old_parts.iter().zip(new_parts)) {
        if op.kind != np.kind {
            return false;
        }
        let old_pid = MotionPartId(old_row.parts.start.saturating_add(pos));
        let new_pid = MotionPartId(new_row.parts.start.saturating_add(pos));
        let (Some(oc), Some(nc)) = (old_t.motion_constants_of(old_pid), new_t.motion_constants_of(new_pid)) else {
            return false;
        };
        if !def_constants_equal(old_t, oc, new_t, nc) {
            return false;
        }
    }
    true
}

/// Check that every part in `m_base..m_base+count` maps contiguously via
/// `old_remap` to `e_base..e_base+count` and fits strictly below `upper_bound`.
fn contiguous_def_range(old_remap: &IdRemap, m_base: u64, count: u64, upper_bound: u64) -> Option<u64> {
    if m_base == 0 || count == 0 {
        return None;
    }
    let e_base = old_remap.to_engine(m_base);
    if e_base == 0 {
        return None;
    }
    let end = e_base.checked_add(count)?;
    if end > upper_bound {
        return None;
    }
    for offset in 0..count {
        let m_id = m_base.checked_add(offset)?;
        let expected_e = e_base.checked_add(offset)?;
        if old_remap.to_engine(m_id) != expected_e {
            return None;
        }
    }
    Some(e_base)
}

/// Emit parentless `Create` + `SetId` writes for a missing `ExitAnimationId`
/// needed by an already-reconciled mounted element or inline arm.
fn create_exit_def_writes(
    new_t: &Tables,
    exit_id: ExitAnimationId,
    engine_path: &[Step],
    engine_next: &mut u64,
    writes_out: &mut AdoptWrites,
) -> Result<(u64, u64, u64), AdoptRefused> {
    let exit_row = new_t
        .exit_animations
        .get(exit_id.index())
        .ok_or_else(|| AdoptRefused::MachineRejected("missing exit animation row".to_owned()))?;
    let objects = new_t
        .exit_objects_of(exit_id)
        .ok_or_else(|| AdoptRefused::MachineRejected("missing exit animation objects".to_owned()))?;
    let count = u64::from(exit_row.objects.len);
    let def_base = *engine_next;
    *engine_next = def_base
        .checked_add(count)
        .ok_or_else(|| AdoptRefused::MachineRejected("exit animation ID space exhausted".to_owned()))?;
    let def_id = def_base
        .checked_add(u64::from(exit_row.definition))
        .ok_or_else(|| AdoptRefused::MachineRejected("exit definition ID overflow".to_owned()))?;
    for (pos, obj) in (0u32..).zip(objects) {
        let id = def_base
            .checked_add(u64::from(pos))
            .ok_or_else(|| AdoptRefused::MachineRejected("exit object ID overflow".to_owned()))?;
        writes_out.creates.push(Write::Create {
            at: engine_path.to_vec(),
            id,
            kind: obj.kind,
            parent: None,
            after: None,
        });
        let row_number = exit_row.objects.start.saturating_add(pos);
        let consts = new_t
            .exit_constants_of(row_number)
            .ok_or_else(|| AdoptRefused::MachineRejected("missing exit constants".to_owned()))?;
        for c in consts {
            let value = def_command_value(new_t, &c.value, def_base)?;
            writes_out.sets.push(Write::SetId {
                at: engine_path.to_vec(),
                id,
                property: c.property,
                value,
            });
        }
    }
    Ok((def_id, def_base, count))
}

/// Match compatible parentless `shared_defs` (transition interpolators, etc.)
/// from `old_shared_defs` to `new_t`'s parentless element sub-objects BEFORE
/// reconciling elements, so BOTH recreated boxes AND hidden/re-shown arms
/// reuse live parentless definitions without leaking fresh IDs.
fn match_compatible_shared_defs(
    old_t: &Tables,
    new_t: &Tables,
    old_remap: &IdRemap,
    old_shared_defs: &[(ElementObjectId, u64)],
    pair_index: &PairIndex,
    upper: u64,
) -> EncodedMap<ElementObjectId, u64> {
    let mut matched: EncodedMap<ElementObjectId, u64> = EncodedMap::new();
    if old_shared_defs.is_empty() {
        return matched;
    }
    let mut old_shared_set: EncodedSet<ElementObjectId> = EncodedSet::new();
    for &(old_def, _) in old_shared_defs {
        old_shared_set.insert(old_def);
    }
    let mut old_def_owners: EncodedMap<ElementObjectId, (ComponentId, ElementId)> = EncodedMap::new();
    for (el_idx, el_row) in old_t.elements.iter().enumerate() {
        let Ok(el_u32) = u32::try_from(el_idx) else { continue };
        let el_id = ElementId(el_u32);
        let Some(objs) = old_t.element_objects_of(el_id) else { continue };
        for (pos, obj) in (0u32..).zip(objs).skip(1) {
            if obj.parent.is_some() {
                continue;
            }
            let def_key = ElementObjectId(el_row.objects.start.saturating_add(pos));
            if old_shared_set.contains(&def_key) {
                old_def_owners.insert(def_key, (el_row.component, el_id));
            }
        }
    }
    // Run passes globally across ALL new parentless shared definitions so
    // exact paired-element definitions (pass 0) are ALWAYS reserved before
    // same-component (pass 1) or general fallback (pass 2) matching can claim
    // them (preventing a prepended box from stealing a paired box's easing def).
    let mut candidates: Vec<(ElementId, Option<&str>, ElementObjectId)> = Vec::new();
    for (el_idx, new_el_row) in new_t.elements.iter().enumerate() {
        let Ok(el_u32) = u32::try_from(el_idx) else { continue };
        let new_el = ElementId(el_u32);
        let Some(objs) = new_t.element_objects_of(new_el) else { continue };
        let new_comp_name = new_t
            .components
            .get(new_el_row.component.index())
            .and_then(|c| new_t.string(c.name));
        for (pos, obj) in (0u32..).zip(objs).skip(1) {
            if obj.parent.is_some() {
                continue;
            }
            let new_def = ElementObjectId(new_el_row.objects.start.saturating_add(pos));
            candidates.push((new_el, new_comp_name, new_def));
        }
    }
    let mut used_old_shared_ids: CompactSet<u64> = CompactSet::new();
    for pass in 0u8..3 {
        if pass == 1 {
            // Reserve every old shared def owned by a paired element before
            // fallback matching so an unpaired/prepended box never steals a
            // paired element's retained ID even when the paired box changed
            // its own easing constants.
            for &(old_def, old_m_id) in old_shared_defs {
                if old_def_owners
                    .get(&old_def)
                    .is_some_and(|(_, old_el)| pair_index.old_to_new.contains_key(old_el))
                {
                    let e_id = old_remap.to_engine(old_m_id);
                    if e_id > 0 && e_id < upper {
                        used_old_shared_ids.insert(e_id);
                    }
                }
            }
        }
        for &(new_el, new_comp_name, new_def) in &candidates {
            if matched.contains_key(&new_def) {
                continue;
            }
            for &(old_def, old_m_id) in old_shared_defs {
                let e_id = old_remap.to_engine(old_m_id);
                if e_id == 0 || e_id >= upper || used_old_shared_ids.contains(&e_id) {
                    continue;
                }
                let owner = old_def_owners.get(&old_def).copied();
                match pass {
                    0 => {
                        if owner.is_none_or(|(_, old_el)| pair_index.old_to_new.get(&old_el) != Some(&new_el)) {
                            continue;
                        }
                    }
                    1 => {
                        let old_comp_name = owner
                            .and_then(|(oc, _)| old_t.components.get(oc.index()))
                            .and_then(|c| old_t.string(c.name));
                        if old_comp_name != new_comp_name {
                            continue;
                        }
                    }
                    _ => {}
                }
                if shared_def_matches(old_t, old_def, new_t, new_def) {
                    used_old_shared_ids.insert(e_id);
                    matched.insert(new_def, e_id);
                    break;
                }
            }
        }
    }
    matched
}

/// Retain structurally unchanged parentless `shared_defs`, `exit_defs`,
/// `follow_defs`, and `motion_defs` from `old_defs`, and create any missing
/// `exit_defs` required by reconciled live elements in `live_exit_ids`.
#[allow(clippy::too_many_arguments)]
fn retain_and_ensure_ab_defs(
    old_plan: &Plan,
    old_root_comp: ComponentId,
    old_remap: &IdRemap,
    old_defs: &OldAbDefs,
    new_plan: &Plan,
    new_root_comp: ComponentId,
    pair_index: &PairIndex,
    shared_surface: bool,
    ab_owner_node: Option<u32>,
    engine_path: &[Step],
    live_exit_ids: &EncodedSet<ExitAnimationId>,
    engine_next: &mut u64,
    preseeded_shared_defs: &EncodedMap<ElementObjectId, u64>,
    pooled_exit_defs: &mut EncodedMap<ExitAnimationId, (u64, u64, u64)>,
    writes_out: &mut AdoptWrites,
) -> Result<RetainedAbDefs, AdoptRefused> {
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    let upper = *engine_next;
    let mut retained = RetainedAbDefs {
        ab_owner_node,
        ..RetainedAbDefs::default()
    };

    // 0. Carry every pre-matched compatible parentless `shared_def` into
    //    `retained.shared_defs`; `assign_page_groups` skips entries already
    //    owned by a mounted content group and reserves standalone identity
    //    slots for reused-on-recreate and unmounted/hidden defs.
    for (new_def, &e_id) in preseeded_shared_defs.iter() {
        if e_id > 0 && e_id < upper {
            retained.shared_defs.push((new_def, e_id));
        }
    }

    // 1. Retain compatible `exit_defs` (preferring paired element ownership first,
    //    then falling back to any structurally identical cached exit definition).
    let mut retained_exit_map: EncodedMap<ExitAnimationId, (u64, u64, u64)> = EncodedMap::new();
    for (idx, new_row) in new_t.exit_animations.iter().enumerate() {
        let Ok(idx_u32) = u32::try_from(idx) else { continue };
        let new_exit = ExitAnimationId(idx_u32);
        if let Some(&cached) = pooled_exit_defs.get(&new_exit) {
            retained_exit_map.insert(new_exit, cached);
            continue;
        }
        let count = u64::from(new_row.objects.len);
        let mut chosen: Option<(u64, u64, u64)> = None;
        for prefer_paired in [true, false] {
            for &(old_exit, old_m_def_id) in &old_defs.exit_defs {
                let Some(old_row) = old_t.exit_animations.get(old_exit.index()) else {
                    continue;
                };
                if prefer_paired && pair_index.old_to_new.get(&old_row.element) != Some(&new_row.element) {
                    continue;
                }
                if !exit_def_matches(old_t, old_exit, new_t, new_exit) {
                    continue;
                }
                let Some(old_m_base) = old_m_def_id.checked_sub(u64::from(old_row.definition)) else {
                    continue;
                };
                if let Some(e_base) = contiguous_def_range(old_remap, old_m_base, count, upper)
                    && let Some(e_def_id) = e_base.checked_add(u64::from(new_row.definition))
                {
                    chosen = Some((e_def_id, e_base, count));
                    break;
                }
            }
            if chosen.is_some() {
                break;
            }
        }
        if let Some(entry) = chosen {
            retained_exit_map.insert(new_exit, entry);
            pooled_exit_defs.insert(new_exit, entry);
        }
    }

    // Ensure every reconciled mounted element/arm that declares an exit
    // animation has a live exit definition on this artboard owner (because
    // Step 4 does not re-run `made::start`/`made::show` for already-made roots).
    for exit_id in live_exit_ids.iter() {
        if retained_exit_map.contains_key(&exit_id) {
            continue;
        }
        if let Some(&cached) = pooled_exit_defs.get(&exit_id) {
            retained_exit_map.insert(exit_id, cached);
            continue;
        }
        let created = create_exit_def_writes(new_t, exit_id, engine_path, engine_next, writes_out)?;
        retained_exit_map.insert(exit_id, created);
        pooled_exit_defs.insert(exit_id, created);
    }
    for (exit_id, (def_id, def_base, count)) in retained_exit_map {
        retained.exit_defs.push((exit_id, def_id, def_base, count));
    }

    // 2. Retain compatible `follow_defs`.
    let mut used_old_follow_bases: CompactSet<u64> = CompactSet::new();
    for (idx, new_row) in new_t.follows.iter().enumerate() {
        let Ok(idx_u32) = u32::try_from(idx) else { continue };
        let new_follow = FollowId(idx_u32);
        let new_comp_name = new_t
            .components
            .get(new_row.component.index())
            .and_then(|c| new_t.string(c.name));
        let new_local_idx = idx.saturating_sub(new_t.follows.partition_point(|r| r.component < new_row.component));
        let count = u64::from(new_row.parts.len);
        let mut chosen: Option<(u64, u64, u64)> = None;
        for prefer_same_slot in [true, false] {
            for &(old_follow, old_m_anim_id) in &old_defs.follow_defs {
                let Some(old_row) = old_t.follows.get(old_follow.index()) else {
                    continue;
                };
                if prefer_same_slot {
                    let old_comp_name = old_t
                        .components
                        .get(old_row.component.index())
                        .and_then(|c| old_t.string(c.name));
                    let old_local_idx = old_follow
                        .index()
                        .saturating_sub(old_t.follows.partition_point(|r| r.component < old_row.component));
                    if old_comp_name != new_comp_name || old_local_idx != new_local_idx {
                        continue;
                    }
                }
                if !follow_def_matches(old_t, old_follow, new_t, new_follow) {
                    continue;
                }
                let Some(old_m_base) = old_m_anim_id.checked_sub(u64::from(old_row.animation)) else {
                    continue;
                };
                if let Some(e_base) = contiguous_def_range(old_remap, old_m_base, count, upper)
                    && !used_old_follow_bases.contains(&e_base)
                    && let Some(e_anim_id) = e_base.checked_add(u64::from(new_row.animation))
                {
                    used_old_follow_bases.insert(e_base);
                    chosen = Some((e_anim_id, e_base, count));
                    break;
                }
            }
            if chosen.is_some() {
                break;
            }
        }
        if let Some((e_anim_id, e_base, count)) = chosen {
            retained.follow_defs.push((new_follow, e_anim_id, e_base, count));
        }
    }

    // 3. Retain compatible `motion_defs` (preserving all pooled per-instance
    //    bases for event-bearing motions when `per_instance` matches).
    let mut used_old_motion_bases: CompactSet<u64> = CompactSet::new();
    for (idx, new_row) in new_t.motions.iter().enumerate() {
        let Ok(idx_u32) = u32::try_from(idx) else { continue };
        let new_motion = MotionId(idx_u32);
        let new_comp_name = new_t
            .components
            .get(new_row.component.index())
            .and_then(|c| new_t.string(c.name));
        let new_local_idx = idx.saturating_sub(new_t.motions.partition_point(|r| r.component < new_row.component));
        let new_per_instance = new_row.has_events && (shared_surface || new_row.component != new_root_comp);
        let count = u64::from(new_row.parts.len);

        // First match an old `MotionId` (preferring same component + local motion index).
        let mut matched_old_motion: Option<MotionId> = None;
        for prefer_same_slot in [true, false] {
            for &(old_motion, old_m_base) in &old_defs.motion_defs {
                let Some(old_row) = old_t.motions.get(old_motion.index()) else {
                    continue;
                };
                let old_per_instance = old_row.has_events && (shared_surface || old_row.component != old_root_comp);
                if old_per_instance != new_per_instance {
                    continue;
                }
                if prefer_same_slot {
                    let old_comp_name = old_t
                        .components
                        .get(old_row.component.index())
                        .and_then(|c| old_t.string(c.name));
                    let old_local_idx = old_motion
                        .index()
                        .saturating_sub(old_t.motions.partition_point(|r| r.component < old_row.component));
                    if old_comp_name != new_comp_name || old_local_idx != new_local_idx {
                        continue;
                    }
                }
                if !motion_def_matches(old_t, old_motion, new_t, new_motion) {
                    continue;
                }
                if let Some(e_base) = contiguous_def_range(old_remap, old_m_base, count, upper)
                    && !used_old_motion_bases.contains(&e_base)
                {
                    matched_old_motion = Some(old_motion);
                    break;
                }
            }
            if matched_old_motion.is_some() {
                break;
            }
        }
        if let Some(old_motion) = matched_old_motion {
            for &(cand_old, old_m_base) in &old_defs.motion_defs {
                if cand_old != old_motion {
                    continue;
                }
                if let Some(e_base) = contiguous_def_range(old_remap, old_m_base, count, upper)
                    && used_old_motion_bases.insert(e_base)
                {
                    retained.motion_defs.push((new_motion, e_base, count));
                    if !new_per_instance {
                        break;
                    }
                }
            }
        }
    }

    Ok(retained)
}

/// Highest live engine object ID referenced anywhere in `(old_view, old_nested)`,
/// including every allocated part of multi-object `exit_defs`, `follow_defs`,
/// `motion_defs`, and `carry_defs`.
fn max_live_engine_id(
    plan: &Plan,
    root_comp: ComponentId,
    root_state: &ComponentView,
    nested: &[Nested],
    remap: &IdRemap,
) -> u64 {
    let t = plan.tables();
    let mut max_id: u64 = 0;
    let mut scan_state = |comp: ComponentId, state: &ComponentView| {
        if let Some(base) = state.made_with {
            let size = plan.instance_size(comp);
            for offset in 0..size {
                if let Some(m_id) = base.checked_add(offset) {
                    max_id = max_id.max(remap.to_engine(m_id));
                }
            }
        }
        if let Some(regions) = t.regions_of(comp) {
            for (k, region) in regions.iter().enumerate() {
                let Some(arm_pos) = state.showing.get(k).copied().flatten() else {
                    continue;
                };
                if matches!(region.kind, RegionKind::For | RegionKind::Children) {
                    continue;
                }
                let Some(arm_id) = region.arms.nth(arm_pos) else { continue };
                let Some(base) = state.made.get(k).copied().flatten() else {
                    continue;
                };
                let size = plan.content_size(arm_id);
                for offset in 0..size {
                    if let Some(m_id) = base.checked_add(offset) {
                        max_id = max_id.max(remap.to_engine(m_id));
                    }
                }
            }
        }
        for &(_, m_id) in &state.shared_defs {
            max_id = max_id.max(remap.to_engine(m_id));
        }
        for &(exit_id, m_def_id) in &state.exit_defs {
            max_id = max_id.max(remap.to_engine(m_def_id));
            if let Some(exit_row) = t.exit_animations.get(exit_id.index())
                && let Some(base) = m_def_id.checked_sub(u64::from(exit_row.definition))
            {
                for offset in 0..u64::from(exit_row.objects.len) {
                    if let Some(m_id) = base.checked_add(offset) {
                        max_id = max_id.max(remap.to_engine(m_id));
                    }
                }
            }
        }
        for &(follow_id, m_anim_id) in &state.follow_defs {
            max_id = max_id.max(remap.to_engine(m_anim_id));
            if let Some(follow_row) = t.follows.get(follow_id.index())
                && let Some(base) = m_anim_id.checked_sub(u64::from(follow_row.animation))
            {
                for offset in 0..u64::from(follow_row.parts.len) {
                    if let Some(m_id) = base.checked_add(offset) {
                        max_id = max_id.max(remap.to_engine(m_id));
                    }
                }
            }
        }
        for &(motion_id, m_base) in &state.motion_defs {
            max_id = max_id.max(remap.to_engine(m_base));
            if let Some(motion_row) = t.motions.get(motion_id.index()) {
                for offset in 0..u64::from(motion_row.parts.len) {
                    if let Some(m_id) = m_base.checked_add(offset) {
                        max_id = max_id.max(remap.to_engine(m_id));
                    }
                }
            }
        }
        if let Some(carry_defs) = &state.carry_defs {
            for &(_, m_id) in &carry_defs.interpolators {
                max_id = max_id.max(remap.to_engine(m_id));
            }
            for (key, m_anim_id) in &carry_defs.animations {
                let mut slots: EncodedSet<u32> = EncodedSet::new();
                for track in &key.tracks {
                    slots.insert(track.slot);
                }
                let track_parts = u64::try_from(key.tracks.len()).unwrap_or(0).saturating_mul(3);
                let slot_parts = u64::try_from(slots.len()).unwrap_or(0);
                let total_parts = 1u64.saturating_add(slot_parts).saturating_add(track_parts);
                for offset in 0..total_parts {
                    if let Some(m_id) = m_anim_id.checked_add(offset) {
                        max_id = max_id.max(remap.to_engine(m_id));
                    }
                }
            }
        }
        for lm in state.live_motions.iter().flatten() {
            if lm.motion != 0 {
                max_id = max_id.max(remap.to_engine(lm.motion));
            }
        }
        for fm in state.follow_motions.iter().flatten() {
            if fm.0 != 0 {
                max_id = max_id.max(remap.to_engine(fm.0));
            }
        }
        if let Some(ce) = &state.carry_easing
            && ce.motion != 0
        {
            max_id = max_id.max(remap.to_engine(ce.motion));
        }
    };

    scan_state(root_comp, root_state);
    for (idx, node) in nested.iter().enumerate() {
        if let Some(comp) = nested_component_in(plan, nested, idx) {
            scan_state(comp, &node.state);
        }
    }
    max_id
}

struct ReconciledComponentTree {
    root_state: ComponentView,
    nested: Vec<Nested>,
    step3_batches: Vec<Vec<Write>>,
    groups: Vec<AssignedContentGroup>,
    retained_defs: Vec<RetainedAbDefs>,
}

/// Reconcile one root component tree (`old_root_state`, `old_nested`) from
/// `old_plan` onto `new_plan`, keeping live engine object IDs for paired
/// elements, emitting causal-ordered Step 3 writes (`End` -> `Create` ->
/// `MoveId` -> `Drop` -> `SetId`), and collecting `AssignedContentGroup`s for
/// Step 5 machine-ID / `IdRemap` assignment.
#[allow(clippy::too_many_arguments)]
fn reconcile_component_tree(
    old_plan: &Plan,
    old_root_comp: ComponentId,
    old_root_state: &ComponentView,
    old_nested: &[Nested],
    old_remap: &IdRemap,
    page_old_defs: &OldAbDefs,
    new_plan: &Plan,
    new_root_comp: ComponentId,
    new_idx: &NewIndex<'_>,
    pair_index: &PairIndex,
    new_root_props: &[(u32, Value)],
    root_props_known: bool,
    slot_policy: SlotAdoptionPolicy<'_>,
    env: &Environment,
    place: Place,
    is_empty_surface: bool,
    shared_surface: bool,
    instance_id: u64,
    bottom_page_id: u64,
    keyframes_hold: Option<&crate::scrub::KeyframesHold>,
    engine_next: &mut u64,
    pooled_shared_defs: &mut EncodedMap<AbOwnerKey, EncodedMap<ElementObjectId, u64>>,
    pooled_exit_defs: &mut EncodedMap<AbOwnerKey, EncodedMap<ExitAnimationId, (u64, u64, u64)>>,
) -> Result<ReconciledComponentTree, AdoptRefused> {
    validate_nested_parent_order(old_nested)?;
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    let mut inst_writes = AdoptWrites::default();
    let mut groups_for_inst: Vec<AssignedContentGroup> = Vec::new();
    let mut all_created_root_ids: CompactSet<u64> = CompactSet::new();
    let mut live_exit_ids_by_ab: EncodedMap<AbOwnerKey, EncodedMap<Option<u32>, EncodedSet<ExitAnimationId>>> =
        EncodedMap::new();

    // Collect live element IDs for every node in `old_nested` first so parent
    // holder resolution works across placed child components.
    let mut old_node_comps: Vec<Option<ComponentId>> = Vec::with_capacity(old_nested.len());
    let mut old_node_elem_ids: Vec<EncodedMap<ElementId, Vec<u64>>> = Vec::with_capacity(old_nested.len());
    let root_old_shared = if is_empty_surface {
        page_old_defs.shared_defs.as_slice()
    } else {
        old_root_state.shared_defs.as_slice()
    };
    let old_root_elem_ids = collect_old_element_ids(old_plan, old_root_comp, old_root_state, root_old_shared, old_remap);
    let mut old_sub_object_root: CompactMap<StepPathKey, CompactMap<u64, u64>> = CompactMap::new();
    let root_ep_key = step_path_key(&[]);
    for ids in old_root_elem_ids.values() {
        if let Some(&root_id) = ids.first() {
            for &sub_id in ids.iter().skip(1) {
                if sub_id != 0
                    && let Some(by_id) = old_sub_object_root.get_or_default(root_ep_key.clone())
                {
                    by_id.insert(sub_id, root_id);
                }
            }
        }
    }
    for (idx, nested) in old_nested.iter().enumerate() {
        let comp = nested_component_in(old_plan, old_nested, idx);
        let ids = if let Some(c) = comp {
            let ab_shared = if is_empty_surface {
                page_old_defs.shared_defs.as_slice()
            } else {
                let ab_node = u32::try_from(idx)
                    .ok()
                    .and_then(|i| ab_owner_node_in(old_plan, old_nested, Some(i)));
                match ab_node {
                    None => old_root_state.shared_defs.as_slice(),
                    Some(owner_i) => old_nested
                        .get(owner_i as usize)
                        .map_or(old_root_state.shared_defs.as_slice(), |n| n.state.shared_defs.as_slice()),
                }
            };
            collect_old_element_ids(old_plan, c, &nested.state, ab_shared, old_remap)
        } else {
            EncodedMap::new()
        };
        if let Ok(idx_u32) = u32::try_from(idx) {
            let ep_key = step_path_key(&engine_path_in(old_plan, old_nested, Some(idx_u32)));
            for el_ids in ids.values() {
                if let Some(&root_id) = el_ids.first() {
                    for &sub_id in el_ids.iter().skip(1) {
                        if sub_id != 0
                            && let Some(by_id) = old_sub_object_root.get_or_default(ep_key.clone())
                        {
                            by_id.insert(sub_id, root_id);
                        }
                    }
                }
            }
        }
        old_node_comps.push(comp);
        old_node_elem_ids.push(ids);
    }

    // Snapshot the old tree's complete sibling order before reconciliation so
    // cross-group sibling reorders (e.g. moving a placed component relative to
    // its parent's authored elements) can be reconciled cleanly at the end.
    let old_tree_order = collect_tree_child_orders(
        old_plan,
        old_root_comp,
        old_root_state,
        old_nested,
        &old_node_comps,
        &old_root_elem_ids,
        &old_node_elem_ids,
    );

    // Track migrated new tree nodes, their element IDs, and mounted status.
    let mut new_nested: Vec<Nested> = Vec::new();
    let mut new_node_comps: Vec<ComponentId> = Vec::new();
    let mut new_node_elem_ids: Vec<EncodedMap<ElementId, Vec<u64>>> = Vec::new();
    let mut new_node_mounted: Vec<bool> = Vec::new();
    let mut new_root_elem_ids: EncodedMap<ElementId, Vec<u64>> = EncodedMap::new();
    let mut old_to_new_nested: EncodedMap<u32, u32> = EncodedMap::new();
    let mut old_to_new_region_by_node: EncodedMap<Option<u32>, EncodedMap<usize, usize>> = EncodedMap::new();
    let mut adopted_row_items: EncodedMap<u32, RowItem> = EncodedMap::new();

    // Migrate root node (`node = None`), applying `new_root_props` BEFORE
    // evaluating newly added state slot initializers under `PreserveLive`.
    let (root_slots, root_props) = match slot_policy {
        SlotAdoptionPolicy::PreserveLive => migrate_component_slots_and_props(
            old_plan,
            old_root_comp,
            old_root_state,
            new_plan,
            new_root_comp,
            new_root_props,
            env.clone(),
            place,
        )?,
        SlotAdoptionPolicy::ReevaluateAtRest { overridden_own } => {
            let valid_props = filter_valid_props(new_t, new_root_comp, new_root_props)?;
            let valid_own = filter_valid_own(new_t, new_root_comp, overridden_own)?;
            component_initial_slots_and_props(new_plan, new_root_comp, &valid_props, &valid_own, env.clone(), place)
                .map_err(|_| AdoptRefused::MachineRejected("failed to initialize root component slots and props".to_owned()))?
        }
    };

    let paused_motions: Option<CompactSet<u64>> = keyframes_hold.map(|h| h.paused_motion_ids());
    let root_ended_motion_elements = collect_ended_motion_elements(
        old_plan,
        old_root_comp,
        old_root_state,
        &old_root_elem_ids,
        old_remap,
        new_plan,
        new_root_comp,
        pair_index,
    );
    stop_old_motions(old_root_state, old_remap, &[], &mut inst_writes.ends);
    if let Some(hold) = keyframes_hold {
        let already_paused = paused_motions.as_ref().cloned().unwrap_or_default();
        inst_writes
            .ends
            .retain(|w| !matches!(w, Write::End { motion, .. } if already_paused.contains(motion)));
        inst_writes.ends.extend(hold.end_resume_writes());
    }
    let root_region_map = match_regions(old_plan, old_root_comp, new_plan, new_root_comp, pair_index);
    old_to_new_region_by_node.insert(None, root_region_map.clone());

    let root_ab_key = if is_empty_surface {
        AbOwnerKey::Page(bottom_page_id)
    } else {
        AbOwnerKey::Node(instance_id, None)
    };
    let mut preseeded_shared_by_ab: EncodedMap<AbOwnerKey, EncodedMap<ElementObjectId, u64>> = EncodedMap::new();
    preseeded_shared_by_ab.insert(
        root_ab_key,
        match_compatible_shared_defs(old_t, new_t, old_remap, root_old_shared, pair_index, *engine_next),
    );
    let empty_preseeded_shared: EncodedMap<ElementObjectId, u64> = EncodedMap::new();
    let mut root_created_objs: CompactSet<u64> = CompactSet::new();
    let mut root_shared_defs: Vec<(ElementObjectId, u64)> = Vec::new();
    let mut root_kept_old: EncodedSet<ElementId> = EncodedSet::new();
    let mut root_pooled_skip: EncodedSet<(ElementId, u32)> = EncodedSet::new();
    let new_root_holder_fn = |holder: ObjectId, cur_elem_ids: &EncodedMap<ElementId, Vec<u64>>| -> Option<ObjectRef> {
        if let Some((el, pos)) = new_plan.made_object(new_root_comp, holder) {
            return cur_elem_ids
                .get(&el)
                .and_then(|ids| ids.get(pos as usize))
                .copied()
                .map(ObjectRef::Id);
        }
        Some(ObjectRef::File(holder))
    };

    // Reconcile root `instance_content`.
    let old_root_ic = if old_root_state.made_with.is_some() {
        old_plan.instance_content(old_root_comp)
    } else {
        &[]
    };
    let new_root_ic = new_plan.instance_content(new_root_comp);
    if !old_root_ic.is_empty() || !new_root_ic.is_empty() {
        let ab_preseeded = preseeded_shared_by_ab
            .get(&root_ab_key)
            .unwrap_or(&empty_preseeded_shared);
        let Some(ab_pool) = pooled_shared_defs.get_or_default(root_ab_key) else {
            return Err(AdoptRefused::MachineRejected("shared def pool capacity exceeded".to_owned()));
        };
        reconcile_content_elements(
            old_plan,
            old_root_comp,
            old_root_ic,
            &old_root_elem_ids,
            &[],
            new_plan,
            new_root_comp,
            new_root_ic,
            &[],
            &new_root_holder_fn,
            pair_index,
            &root_ended_motion_elements,
            &[],
            engine_next,
            ab_preseeded,
            ab_pool,
            &mut root_kept_old,
            &mut new_root_elem_ids,
            &mut root_pooled_skip,
            &mut root_created_objs,
            &mut all_created_root_ids,
            &mut root_shared_defs,
            &mut inst_writes,
        )?;
    }
    if !new_root_ic.is_empty() {
        if let Some(by_node) = live_exit_ids_by_ab.get_or_default(root_ab_key)
            && let Some(ab_exits) = by_node.get_or_default(None)
        {
            for &el in new_root_ic {
                if let Some(exit_id) = new_plan.element_exit(el) {
                    ab_exits.insert(exit_id);
                }
            }
        }
        groups_for_inst.push(AssignedContentGroup {
            node: None,
            region_k: None,
            ab_owner_node: None,
            live_ids: build_group_live_ids(new_root_ic, &new_root_elem_ids, &root_pooled_skip),
            shared_defs: core::mem::take(&mut root_shared_defs),
        });
    }

    // Reconcile root showing inline arms in strict outer-before-inner order.
    let new_root_regions = new_t.regions_of(new_root_comp).unwrap_or(&[]);
    let mut root_showing: Vec<Option<u32>> = new_root_regions
        .iter()
        .map(|r| (r.kind == RegionKind::For).then_some(0))
        .collect();
    let root_made: Vec<Option<u64>> = vec![None; new_root_regions.len()];
    let root_old_exits: &[(ExitAnimationId, u64)] = if is_empty_surface {
        &page_old_defs.exit_defs
    } else {
        &old_root_state.exit_defs
    };
    let root_preseeded = preseeded_shared_by_ab
        .get(&root_ab_key)
        .unwrap_or(&empty_preseeded_shared);
    let root_hiding_regions = reconcile_inline_arms(
        old_plan,
        old_root_comp,
        old_root_state,
        &old_root_elem_ids,
        &[],
        root_old_exits,
        old_remap,
        &[],
        new_plan,
        None,
        new_root_comp,
        &root_slots,
        &root_props,
        &[],
        &[],
        &new_root_holder_fn,
        &root_region_map,
        pair_index,
        &root_ended_motion_elements,
        root_props_known,
        env,
        place,
        root_ab_key,
        None,
        is_empty_surface,
        engine_next,
        root_preseeded,
        pooled_shared_defs,
        &mut root_showing,
        &mut root_kept_old,
        &mut new_root_elem_ids,
        &mut root_created_objs,
        &mut all_created_root_ids,
        &mut live_exit_ids_by_ab,
        &mut groups_for_inst,
        &mut inst_writes,
    )?;

    let root_written = preserve_written_bindings(
        old_plan,
        old_root_comp,
        old_root_state,
        &old_root_elem_ids,
        &[],
        new_plan,
        new_root_comp,
        &new_root_elem_ids,
        &[],
        &root_created_objs,
    );

    let mut new_root_state = ComponentView {
        slots: root_slots,
        props: root_props,
        item: None,
        written: root_written,
        inputs: vec![None; new_t.inputs_of(new_root_comp).map_or(0, |s| s.len())],
        showing: root_showing,
        made: root_made,
        made_with: None,
        exit_defs: Vec::new(),
        follow_defs: Vec::new(),
        shared_defs: Vec::new(),
        follow_motions: vec![None; new_t.follows_of(new_root_comp).len()],
        motion_defs: Vec::new(),
        live_motions: vec![None; new_t.motions_of(new_root_comp).len()],
        carry_easing: None,
        carry_defs: None,
        fresh: true,
    };

    // Migrate nested nodes top-down, propagating `old_node_was_live`,
    // `old_node_hiding`, and `hiding_regions_by_new_node` across both inline
    // branches and transparent/placed component wrappers. Cache evaluated `for`
    // lists per `(parent_node, region_k)` so row lookup stays O(N log N).
    type SortedForRows = Vec<(Value, RowItem)>;
    let mut for_rows_cache: EncodedMap<(Option<u32>, usize), Option<SortedForRows>> = EncodedMap::new();
    let mut old_node_was_live: Vec<bool> = vec![false; old_nested.len()];
    let mut old_node_hiding: Vec<bool> = vec![false; old_nested.len()];
    let mut hiding_regions_by_new_node: EncodedMap<Option<u32>, EncodedSet<usize>> = EncodedMap::new();
    hiding_regions_by_new_node.insert(None, root_hiding_regions);

    for (old_idx, old_node) in old_nested.iter().enumerate() {
        let Ok(old_idx_u32) = u32::try_from(old_idx) else { continue };
        let Some(old_comp) = old_node_comps.get(old_idx).copied().flatten() else {
            continue;
        };
        let old_comp_name = old_t
            .components
            .get(old_comp.index())
            .and_then(|c| old_t.string(c.name))
            .ok_or_else(|| AdoptRefused::MissingComponent("unnamed live nested component".to_owned()))?;
        // Under `PreserveLive`, every live component must still exist in the new plan.
        if matches!(slot_policy, SlotAdoptionPolicy::PreserveLive) && !new_idx.components.contains_key(old_comp_name) {
            return Err(AdoptRefused::MissingComponent(format!(
                "live nested component `{old_comp_name}` was removed from the new plan"
            )));
        }

        let old_parent_comp = match old_node.parent {
            None => old_root_comp,
            Some(p) => match old_node_comps.get(p as usize).copied().flatten() {
                Some(c) => c,
                None => continue,
            },
        };
        let old_parent_row = old_t
            .components
            .get(old_parent_comp.index())
            .ok_or_else(|| AdoptRefused::MachineRejected("missing old parent component".to_owned()))?;
        let old_reg_k = old_node
            .step
            .region
            .0
            .checked_sub(old_parent_row.regions.start)
            .and_then(|o| usize::try_from(o).ok());

        // Compute top-down whether this node was actually live in `old` (even
        // for transparent wrappers whose own `instance_size == 0` -> `made_with == None`).
        let old_parent_showing_arm = old_reg_k.and_then(|ok| match old_node.parent {
            None => old_root_state.showing.get(ok).copied().flatten(),
            Some(p) => old_nested.get(p as usize).and_then(|n| n.state.showing.get(ok).copied().flatten()),
        });
        let was_showing_arm = match old_node.step.key {
            Key::Row(_) => true,
            Key::Arm(arm_pos) => old_parent_showing_arm == Some(arm_pos),
        };
        let old_is_placed = is_placed_node(old_plan, old_nested, Some(old_idx_u32));
        let old_parent_was_live = match old_node.parent {
            None => true,
            Some(p) => old_node_was_live.get(p as usize).copied().unwrap_or(false),
        };
        let old_parent_enclosing_unmounted = match old_node.parent {
            None => region_inside_unmounted_arm(old_plan, old_root_comp, old_root_state, old_node.step.region),
            Some(p) => old_nested
                .get(p as usize)
                .is_some_and(|pn| region_inside_unmounted_arm(old_plan, old_parent_comp, &pn.state, old_node.step.region)),
        };
        let old_was_live = old_parent_was_live
            && !old_parent_enclosing_unmounted
            && (was_showing_arm || (!is_empty_surface && !old_is_placed && old_node.state.made_with.is_some()));
        if let Some(slot) = old_node_was_live.get_mut(old_idx) {
            *slot = old_was_live;
        }
        let old_parent_hiding = old_node
            .parent
            .is_some_and(|p| old_node_hiding.get(p as usize).copied().unwrap_or(false));

        let old_ep = engine_path_in(old_plan, old_nested, Some(old_idx_u32));
        stop_old_motions(&old_node.state, old_remap, &old_ep, &mut inst_writes.ends);
        if let Some(hold) = keyframes_hold {
            let already_paused = hold.paused_motion_ids();
            inst_writes
                .ends
                .retain(|w| !matches!(w, Write::End { motion, .. } if already_paused.contains(motion)));
        }

        let old_ab_exits: &[(ExitAnimationId, u64)] = if is_empty_surface {
            &page_old_defs.exit_defs
        } else {
            match ab_owner_node_in(old_plan, old_nested, Some(old_idx_u32)) {
                None => &old_root_state.exit_defs,
                Some(o) => old_nested
                    .get(o as usize)
                    .map_or(&[][..], |n| n.state.exit_defs.as_slice()),
            }
        };

        let drop_old_child = |play_exit: bool, inst_writes: &mut AdoptWrites| {
            if !old_was_live {
                return;
            }
            if let Some(old_ids) = old_node_elem_ids.get(old_idx) {
                let exit_ctx = play_exit.then_some((old_ab_exits, old_remap));
                drop_old_subtree_elements(
                    old_plan,
                    old_comp,
                    &old_node.state,
                    old_ids,
                    &old_ep,
                    exit_ctx,
                    &mut inst_writes.drops,
                );
            }
        };

        // Check if parent migrated. When a placed parent component was removed
        // or skipped (e.g. a transparent wrapper with zero engine objects of
        // its own), continue dropping live placed descendants whose actual
        // owning holder was NOT dropped (preserving exit animations when the
        // ancestor was hiding!).
        let new_parent: Option<u32> = match old_node.parent {
            None => None,
            Some(p) => match old_to_new_nested.get(&p).copied() {
                Some(np) => Some(np),
                None => {
                    if let Some(slot) = old_node_hiding.get_mut(old_idx) {
                        *slot = old_parent_hiding;
                    }
                    if old_is_placed {
                        drop_old_child(old_parent_hiding, &mut inst_writes);
                    }
                    continue;
                }
            },
        };

        let new_parent_comp = match new_parent {
            None => new_root_comp,
            Some(np) => match new_node_comps.get(np as usize).copied() {
                Some(c) => c,
                None => continue,
            },
        };
        let mapped_new_reg = old_reg_k.and_then(|ok| {
            old_to_new_region_by_node
                .get(&old_node.parent)
                .and_then(|m| m.get(&ok).copied())
        });

        let new_parent_row = new_t
            .components
            .get(new_parent_comp.index())
            .ok_or_else(|| AdoptRefused::MachineRejected("missing new parent component".to_owned()))?;

        let mapped_step = mapped_new_reg.and_then(|nk| {
            let new_reg_id = RegionId(new_parent_row.regions.start.saturating_add(u32::try_from(nk).ok()?));
            Some((nk, Step { region: new_reg_id, key: old_node.step.key.clone() }))
        });

        // Check if this nested node's region still exists and still shows the
        // same component name (O(depth), zero full-tree clones).
        let new_child_comp = mapped_step.as_ref().and_then(|(_, step)| {
            nested_component_for_step(new_plan, &new_nested, new_parent, step)
        });

        let same_comp = new_child_comp.is_some_and(|nc| {
            new_t
                .components
                .get(nc.index())
                .and_then(|c| new_t.string(c.name))
                == Some(old_comp_name)
        });

        let carried_hidden_forbidden = !was_showing_arm
            && mapped_step.as_ref().is_some_and(|(_, step)| {
                new_t
                    .regions
                    .get(step.region.index())
                    .is_some_and(|r| r.reset || matches!(r.kind, RegionKind::Use | RegionKind::Children))
            });

        let (Some((new_parent_reg_k, new_step)), Some(new_comp)) = (
            mapped_step.filter(|_| !carried_hidden_forbidden),
            new_child_comp.filter(|_| same_comp),
        ) else {
            if let Some(slot) = old_node_hiding.get_mut(old_idx) {
                *slot = old_parent_hiding;
            }
            drop_old_child(old_parent_hiding, &mut inst_writes);
            continue;
        };

        let new_reg_row = new_t
            .regions
            .get(new_step.region.index())
            .ok_or_else(|| AdoptRefused::MachineRejected("new child region missing".to_owned()))?;
        let parent_mounted = match new_parent {
            None => true,
            Some(np) => new_node_mounted.get(np as usize).copied().unwrap_or(false),
        };
        let parent_state_ref = match new_parent {
            None => &new_root_state,
            Some(np) => new_nested
                .get(np as usize)
                .map(|n| &n.state)
                .ok_or_else(|| AdoptRefused::MachineRejected("migrated parent state missing".to_owned()))?,
        };
        let empty_elem_ids = EncodedMap::new();
        let holder_mounted = if !parent_mounted {
            false
        } else if let Some((holder_el, _)) = new_plan.made_object(new_parent_comp, new_reg_row.object) {
            let parent_ids = match new_parent {
                None => &new_root_elem_ids,
                Some(np) => new_node_elem_ids.get(np as usize).unwrap_or(&empty_elem_ids),
            };
            parent_ids.contains_key(&holder_el)
        } else {
            true
        };
        let enclosing_hidden = parent_mounted
            && region_inside_unmounted_arm(new_plan, new_parent_comp, parent_state_ref, new_step.region);
        let enclosing_hiding = old_parent_hiding
            || hiding_regions_by_new_node
                .get(&new_parent)
                .is_some_and(|h| region_inside_hiding_arm(new_plan, new_parent_comp, h, new_step.region));
        let placed_arm_hiding = root_props_known
            && parent_mounted
            && !enclosing_hidden
            && holder_mounted
            && (old_is_placed || new_reg_row.reset)
            && (matches!(new_reg_row.kind, RegionKind::If | RegionKind::Hidden | RegionKind::Match)
                || (new_reg_row.kind == RegionKind::Children && new_reg_row.subject.is_some()))
            && match new_step.key {
                Key::Arm(arm_pos) => region_target_arm(
                    new_plan,
                    new_parent_comp,
                    &parent_state_ref.slots,
                    &parent_state_ref.props,
                    new_parent_reg_k,
                    env,
                    place,
                )
                .is_some_and(|target| target != Some(arm_pos)),
                Key::Row(_) => false,
            };

        // Resolve keyed `for` row presence upfront when the new list evaluates
        // cleanly: if a row's key was removed by `new_plan`, treat it as hiding
        // (dropping its existing live subtree with cached exit animation without
        // mutating its contents to the new template!) and omit it from `new_nested`.
        let (for_row_removed, pre_adopted_row): (bool, Option<RowItem>) =
            if let Key::Row(ref row_key) = new_step.key {
                if root_props_known && parent_mounted && !enclosing_hidden && holder_mounted {
                    let cache_key = (new_parent, new_parent_reg_k);
                    let rows_opt = for_rows_cache.get_or_insert_with(cache_key, || {
                        for_region_rows(
                            new_plan,
                            new_parent_comp,
                            &parent_state_ref.slots,
                            &parent_state_ref.props,
                            new_parent_reg_k,
                            env,
                            place,
                        )
                    });
                    match rows_opt.as_deref().and_then(Option::as_deref) {
                        Some(sorted) => match find_for_row(sorted, row_key) {
                            Some(found) => (false, Some(found.clone())),
                            None => (true, None),
                        },
                        None => (false, None),
                    }
                } else {
                    (false, None)
                }
            } else {
                (false, None)
            };

        // Unified top-down mountedness & drop rule:
        //  - Every node whose ancestor is unmounted, whose enclosing inline
        //    arm/holder is unmounted, whose own branch is hiding, or whose
        //    keyed `for` row was removed by `new_plan` transitions to `!is_mounted`.
        //  - Whenever `old_was_live && !is_mounted`, drop live engine roots
        //    (walking through transparent wrappers via `is_old_holder_dropped`)
        //    and preserve cached `-primer-exit-animation` definitions whenever
        //    `child_is_hiding` is true!
        //  - Resettable / Use / Children / For nodes directly under a mounted
        //    parent whose branch unmounted do NOT migrate into `new_nested`;
        //    `keep if` roots and descendants carried under an unmounted `keep if`
        //    parent migrate with `is_mounted = false` (matching `How::Carry`).
        let child_is_hiding = enclosing_hiding || placed_arm_hiding || for_row_removed;
        if let Some(slot) = old_node_hiding.get_mut(old_idx) {
            *slot = child_is_hiding;
        }
        let own_branch_unmounted = enclosing_hidden || !holder_mounted || placed_arm_hiding || for_row_removed;
        let is_mounted = parent_mounted && !own_branch_unmounted && old_was_live;
        let mut dropped_old_child = false;
        if old_was_live && !is_mounted {
            drop_old_child(child_is_hiding, &mut inst_writes);
            dropped_old_child = true;
        }
        if parent_mounted
            && own_branch_unmounted
            && (new_reg_row.reset || matches!(new_reg_row.kind, RegionKind::Use | RegionKind::Children | RegionKind::For))
        {
            continue;
        }

        // Check `for` row item type compatibility. Keep the intermediate
        // migrated `RowItem.index` compact (`0..migrated_row_count`) so
        // `settle_tree` always validates (even when rows are prepended or
        // earlier rows were removed), while passing the adopted `(item, index)`
        // into the `nested_placement_props` probe so newly added slots under
        // `PreserveLive` initialize from the adopted row item and index!
        let compact_row_idx: Option<u32> = if matches!(new_step.key, Key::Row(_)) {
            let cur = match new_parent {
                None => new_root_state.showing.get(new_parent_reg_k).copied().flatten(),
                Some(np) => new_nested
                    .get(np as usize)
                    .and_then(|n| n.state.showing.get(new_parent_reg_k).copied().flatten()),
            };
            Some(cur.unwrap_or(0))
        } else {
            None
        };
        let (probe_item, migrated_item) = if let Some(old_row_item) = &old_node.state.item {
            let old_reg = old_t
                .regions
                .get(old_node.step.region.index())
                .ok_or_else(|| AdoptRefused::IncompatibleState("old for region missing".to_owned()))?;
            let item_compatible = match (old_reg.item, new_reg_row.item) {
                (Some(old_item_ty), Some(new_item_ty)) => {
                    types_compatible(old_t, old_item_ty, new_t, new_item_ty, 0) && new_t.fits(&old_row_item.item, new_item_ty)
                }
                _ => true,
            };
            if !item_compatible {
                match slot_policy {
                    SlotAdoptionPolicy::PreserveLive => {
                        return Err(AdoptRefused::IncompatibleState(format!(
                            "for row item type changed incompatibly on `{old_comp_name}`"
                        )));
                    }
                    SlotAdoptionPolicy::ReevaluateAtRest { .. } => {
                        if !dropped_old_child {
                            drop_old_child(child_is_hiding, &mut inst_writes);
                        }
                        continue;
                    }
                }
            }
            let probe = pre_adopted_row.unwrap_or_else(|| RowItem {
                item: old_row_item.item.clone(),
                index: old_row_item.index,
            });
            let migrated = RowItem {
                item: old_row_item.item.clone(),
                index: compact_row_idx.unwrap_or(old_row_item.index),
            };
            (Some(probe), Some(migrated))
        } else {
            (None, None)
        };

        let new_nested_idx = u32::try_from(new_nested.len())
            .map_err(|_| AdoptRefused::MachineRejected("nested index overflow".to_owned()))?;
        let child_region_map = match_regions(old_plan, old_comp, new_plan, new_comp, pair_index);
        old_to_new_region_by_node.insert(Some(old_idx_u32), child_region_map.clone());

        // Record adopted `RowItem` for migrated `Key::Row` nodes in a side map
        // so slotted descendants (e.g. `Row -> Wrapper -> Badge(prefix=item.label)`)
        // read the adopted item/index without mutating `new_nested[i].state.item`.
        if let Some(ref probe) = probe_item {
            adopted_row_items.insert(new_nested_idx, probe.clone());
        }

        // Resolve updated placement props from the migrated parent chain in
        // `new_plan` using temporary push/pop on `new_nested` (O(depth), zero
        // full-tree clones!) so newly added child own slots initialize from the
        // new placement props and adopted row `(item, index)`.
        let child_prop_overrides: Vec<(u32, Value)> = {
            new_nested.push(Nested {
                parent: new_parent,
                step: new_step.clone(),
                state: ComponentView {
                    slots: Vec::new(),
                    props: Vec::new(),
                    item: probe_item,
                    written: Vec::new(),
                    inputs: Vec::new(),
                    showing: Vec::new(),
                    made: Vec::new(),
                    made_with: None,
                    exit_defs: Vec::new(),
                    follow_defs: Vec::new(),
                    shared_defs: Vec::new(),
                    follow_motions: Vec::new(),
                    motion_defs: Vec::new(),
                    live_motions: Vec::new(),
                    carry_easing: None,
                    carry_defs: None,
                    fresh: true,
                },
            });
            let resolved = nested_placement_props_compact(
                new_plan,
                new_root_comp,
                &new_root_state,
                &new_nested,
                &adopted_row_items,
                new_nested_idx,
                env,
                place,
            )
            .unwrap_or_default();
            new_nested.pop();
            resolved
        };

        // Migrate nested component's own slots and props.
        let (child_slots, child_props) = match slot_policy {
            SlotAdoptionPolicy::PreserveLive => migrate_component_slots_and_props(
                old_plan,
                old_comp,
                &old_node.state,
                new_plan,
                new_comp,
                &child_prop_overrides,
                env.clone(),
                place,
            )?,
            SlotAdoptionPolicy::ReevaluateAtRest { .. } => component_initial_slots_and_props(
                new_plan,
                new_comp,
                &child_prop_overrides,
                &[],
                env.clone(),
                place,
            )
            .map_err(|_| AdoptRefused::MachineRejected(format!("failed to initialize nested `{old_comp_name}`")))?,
        };

        // Push placeholder node first so `placed_arm_chain_in` / `engine_path_in`
        // can inspect it.
        let new_child_regions = new_t.regions_of(new_comp).unwrap_or(&[]);
        let placeholder_state = ComponentView {
            slots: child_slots,
            props: child_props,
            item: migrated_item,
            written: vec![None; new_t.bindings_of(new_comp).map_or(0, |s| s.len())],
            inputs: vec![None; new_t.inputs_of(new_comp).map_or(0, |s| s.len())],
            showing: vec![None; new_child_regions.len()],
            made: vec![None; new_child_regions.len()],
            made_with: None,
            exit_defs: Vec::new(),
            follow_defs: Vec::new(),
            shared_defs: Vec::new(),
            follow_motions: vec![None; new_t.follows_of(new_comp).len()],
            motion_defs: Vec::new(),
            live_motions: vec![None; new_t.motions_of(new_comp).len()],
            carry_easing: None,
            carry_defs: None,
            fresh: true,
        };
        new_nested.push(Nested {
            parent: new_parent,
            step: new_step.clone(),
            state: placeholder_state,
        });
        new_node_comps.push(new_comp);
        new_node_elem_ids.push(EncodedMap::new());
        new_node_mounted.push(is_mounted);
        old_to_new_nested.insert(old_idx_u32, new_nested_idx);

        // Update parent's `showing` entry for this migrated child so `showing`
        // and `nested` always agree for `settle_tree` (keeping carried placed
        // children under an unmounted `keep if` parent visible in its logical
        // `showing` while leaving a hiding `keep if` root's `showing` as `None`).
        let parent_showing = match new_parent {
            None => new_root_state.showing.get_mut(new_parent_reg_k),
            Some(np) => new_nested.get_mut(np as usize).and_then(|n| n.state.showing.get_mut(new_parent_reg_k)),
        };
        if let Some(slot) = parent_showing {
            match new_step.key {
                Key::Row(_) => {
                    let cur = slot.unwrap_or(0);
                    *slot = Some(cur.saturating_add(1));
                }
                Key::Arm(arm_pos) if is_mounted || (!parent_mounted && was_showing_arm) => {
                    *slot = Some(arm_pos);
                }
                Key::Arm(_) => {}
            }
        }

        let old_placing = placed_arm_chain_in(old_plan, old_nested, Some(old_idx_u32));
        let new_placing = placed_arm_chain_in(new_plan, &new_nested, Some(new_nested_idx));
        let new_ep = engine_path_in(new_plan, &new_nested, Some(new_nested_idx));
        let child_ab_owner_node = ab_owner_node_in(new_plan, &new_nested, Some(new_nested_idx));
        let child_ab_key = if is_empty_surface {
            AbOwnerKey::Page(bottom_page_id)
        } else {
            AbOwnerKey::Node(instance_id, child_ab_owner_node)
        };

        let empty_map = EncodedMap::new();
        let old_ids_for_node = old_node_elem_ids.get(old_idx).unwrap_or(&empty_map);
        let mut child_elem_ids: EncodedMap<ElementId, Vec<u64>> = EncodedMap::new();
        let mut child_created_objs: CompactSet<u64> = CompactSet::new();
        let mut child_shared_defs: Vec<(ElementObjectId, u64)> = Vec::new();
        let mut child_kept_old: EncodedSet<ElementId> = EncodedSet::new();
        let mut child_pooled_skip: EncodedSet<(ElementId, u32)> = EncodedSet::new();

        let resolve_new_holder_for_child = |holder: ObjectId, cur_child_ids: &EncodedMap<ElementId, Vec<u64>>| -> Option<ObjectRef> {
            if let Some((el, pos)) = new_plan.made_object(new_comp, holder) {
                return cur_child_ids
                    .get(&el)
                    .and_then(|ids| ids.get(pos as usize))
                    .copied()
                    .map(ObjectRef::Id);
            }
            let mut cur = Some(new_nested_idx);
            let mut obj = holder;
            for _ in 0..=32 {
                if cur != Some(new_nested_idx) {
                    let (comp, elem_ids) = match cur {
                        None => (new_root_comp, &new_root_elem_ids),
                        Some(i) => (*new_node_comps.get(i as usize)?, new_node_elem_ids.get(i as usize)?),
                    };
                    if let Some((el, pos)) = new_plan.made_object(comp, obj) {
                        return elem_ids.get(&el).and_then(|ids| ids.get(pos as usize)).copied().map(ObjectRef::Id);
                    }
                }
                if !is_placed_node(new_plan, &new_nested, cur) {
                    return Some(ObjectRef::File(obj));
                }
                if obj != ObjectId(0) {
                    return None;
                }
                let n = cur.and_then(|i| new_nested.get(i as usize))?;
                obj = new_t.regions.get(n.step.region.index())?.object;
                cur = n.parent;
            }
            None
        };

        // Reconcile nested node's `instance_content` and inline arms ONLY when
        // mounted; carried hidden `keep if` subtrees remain unmounted
        // (`made_with: None`, `fresh: true`) until the reactive pass shows them.
        let mut child_showing: Vec<Option<u32>> = new_child_regions
            .iter()
            .map(|r| (r.kind == RegionKind::For).then_some(0))
            .collect();
        if is_mounted {
            if !is_empty_surface && !preseeded_shared_by_ab.contains_key(&child_ab_key) {
                let old_ab_shared: &[(ElementObjectId, u64)] = match ab_owner_node_in(old_plan, old_nested, Some(old_idx_u32)) {
                    None => old_root_state.shared_defs.as_slice(),
                    Some(o) => old_nested
                        .get(o as usize)
                        .map_or(&[][..], |n| n.state.shared_defs.as_slice()),
                };
                preseeded_shared_by_ab.insert(
                    child_ab_key,
                    match_compatible_shared_defs(old_t, new_t, old_remap, old_ab_shared, pair_index, *engine_next),
                );
            }
            let child_ended_motion_elements = collect_ended_motion_elements(
                old_plan,
                old_comp,
                &old_node.state,
                old_ids_for_node,
                old_remap,
                new_plan,
                new_comp,
                pair_index,
            );
            let old_ic = if old_node.state.made_with.is_some() {
                old_plan.instance_content(old_comp)
            } else {
                &[]
            };
            let new_ic = new_plan.instance_content(new_comp);
            let child_preseeded = preseeded_shared_by_ab
                .get(&child_ab_key)
                .unwrap_or(&empty_preseeded_shared);
            if !old_ic.is_empty() || !new_ic.is_empty() {
                let Some(ab_pool) = pooled_shared_defs.get_or_default(child_ab_key) else {
                    return Err(AdoptRefused::MachineRejected("shared def pool capacity exceeded".to_owned()));
                };
                reconcile_content_elements(
                    old_plan,
                    old_comp,
                    old_ic,
                    old_ids_for_node,
                    &old_placing,
                    new_plan,
                    new_comp,
                    new_ic,
                    &new_placing,
                    &resolve_new_holder_for_child,
                    pair_index,
                    &child_ended_motion_elements,
                    &new_ep,
                    engine_next,
                    child_preseeded,
                    ab_pool,
                    &mut child_kept_old,
                    &mut child_elem_ids,
                    &mut child_pooled_skip,
                    &mut child_created_objs,
                    &mut all_created_root_ids,
                    &mut child_shared_defs,
                    &mut inst_writes,
                )?;
            }
            if !new_ic.is_empty() {
                let exit_node = if is_empty_surface { None } else { child_ab_owner_node };
                if let Some(by_node) = live_exit_ids_by_ab.get_or_default(child_ab_key)
                    && let Some(ab_exits) = by_node.get_or_default(exit_node)
                {
                    for &el in new_ic {
                        if let Some(exit_id) = new_plan.element_exit(el) {
                            ab_exits.insert(exit_id);
                        }
                    }
                }
                groups_for_inst.push(AssignedContentGroup {
                    node: Some(new_nested_idx),
                    region_k: None,
                    ab_owner_node: child_ab_owner_node,
                    live_ids: build_group_live_ids(new_ic, &child_elem_ids, &child_pooled_skip),
                    shared_defs: core::mem::take(&mut child_shared_defs),
                });
            }

            let (child_slots_ref, child_props_ref) = new_nested
                .get(new_nested_idx as usize)
                .map_or((&[][..], &[][..]), |n| (n.state.slots.as_slice(), n.state.props.as_slice()));
            let child_hiding_regions = reconcile_inline_arms(
                old_plan,
                old_comp,
                &old_node.state,
                old_ids_for_node,
                &old_placing,
                old_ab_exits,
                old_remap,
                &old_ep,
                new_plan,
                Some(new_nested_idx),
                new_comp,
                child_slots_ref,
                child_props_ref,
                &new_placing,
                &new_ep,
                &resolve_new_holder_for_child,
                &child_region_map,
                pair_index,
                &child_ended_motion_elements,
                root_props_known,
                env,
                place,
                child_ab_key,
                child_ab_owner_node,
                is_empty_surface,
                engine_next,
                child_preseeded,
                pooled_shared_defs,
                &mut child_showing,
                &mut child_kept_old,
                &mut child_elem_ids,
                &mut child_created_objs,
                &mut all_created_root_ids,
                &mut live_exit_ids_by_ab,
                &mut groups_for_inst,
                &mut inst_writes,
            )?;
            hiding_regions_by_new_node.insert(Some(new_nested_idx), child_hiding_regions);
        }

        let child_written = if is_mounted {
            preserve_written_bindings(
                old_plan,
                old_comp,
                &old_node.state,
                old_ids_for_node,
                &old_placing,
                new_plan,
                new_comp,
                &child_elem_ids,
                &new_placing,
                &child_created_objs,
            )
        } else {
            vec![None; new_t.bindings_of(new_comp).map_or(0, |s| s.len())]
        };

        if let Some(node_mut) = new_nested.get_mut(new_nested_idx as usize) {
            node_mut.state.showing = child_showing;
            node_mut.state.written = child_written;
        }
        if let Some(slot) = new_node_elem_ids.get_mut(new_nested_idx as usize) {
            *slot = child_elem_ids;
        }
    }

    // Compact intermediate migrated `For` row indices (`0..migrated_row_count`)
    // per `(parent, region)` so `settle_tree` validates `row.index < count` even
    // when rows are prepended (`[a, b] -> [c, a, b]`). Newly added child slots
    // already read the exact adopted `(item, index)` during `nested_placement_props`
    // above, and Step 4 reactive follow updates rows to their final indices.
    let mut migrated_row_counts: EncodedMap<(Option<u32>, RegionId), u32> = EncodedMap::new();
    for node in &mut new_nested {
        if matches!(node.step.key, Key::Row(_))
            && let Some(row_item) = node.state.item.as_mut()
            && let Some(next_idx) = migrated_row_counts.get_or_insert((node.parent, node.step.region), 0)
        {
            row_item.index = *next_idx;
            *next_idx = next_idx.saturating_add(1);
        }
    }

    // Reconcile sibling order and reparenting across ALL mounted content groups
    // sharing each engine parent in one tree-wide pass.
    let new_node_comps_opt: Vec<Option<ComponentId>> = new_node_comps.iter().copied().map(Some).collect();
    let new_tree_order = collect_tree_child_orders(
        new_plan,
        new_root_comp,
        &new_root_state,
        &new_nested,
        &new_node_comps_opt,
        &new_root_elem_ids,
        &new_node_elem_ids,
    );
    reconcile_tree_sibling_order(
        &old_tree_order,
        &new_tree_order,
        &all_created_root_ids,
        &mut inst_writes,
    );
    finalize_drops_with_moves(&old_tree_order, &old_sub_object_root, &mut inst_writes);

    // Retain unchanged parentless animation & shared definitions
    // (`shared_defs`, `exit_defs`, `follow_defs`, `motion_defs`) and ensure
    // live reconciled elements with exit animations have definitions created
    // before Step 4.
    let mut retained_defs: Vec<RetainedAbDefs> = Vec::new();
    let empty_exits = EncodedSet::new();
    if is_empty_surface {
        let live_exits = live_exit_ids_by_ab
            .get(&root_ab_key)
            .and_then(|by_node| by_node.get(&None))
            .unwrap_or(&empty_exits);
        let preseeded = preseeded_shared_by_ab
            .get(&root_ab_key)
            .unwrap_or(&empty_preseeded_shared);
        let Some(pool) = pooled_exit_defs.get_or_default(root_ab_key) else {
            return Err(AdoptRefused::MachineRejected("exit def pool capacity exceeded".to_owned()));
        };
        let retained = retain_and_ensure_ab_defs(
            old_plan,
            old_root_comp,
            old_remap,
            page_old_defs,
            new_plan,
            new_root_comp,
            pair_index,
            shared_surface,
            None,
            &[],
            live_exits,
            engine_next,
            preseeded,
            pool,
            &mut inst_writes,
        )?;
        retained_defs.push(retained);
    } else {
        let root_old_defs = OldAbDefs {
            shared_defs: old_root_state.shared_defs.clone(),
            exit_defs: old_root_state.exit_defs.clone(),
            follow_defs: old_root_state.follow_defs.clone(),
            motion_defs: old_root_state.motion_defs.clone(),
        };
        let live_exits = live_exit_ids_by_ab
            .get(&root_ab_key)
            .and_then(|by_node| by_node.get(&None))
            .unwrap_or(&empty_exits);
        let preseeded = preseeded_shared_by_ab
            .get(&root_ab_key)
            .unwrap_or(&empty_preseeded_shared);
        let Some(pool) = pooled_exit_defs.get_or_default(root_ab_key) else {
            return Err(AdoptRefused::MachineRejected("exit def pool capacity exceeded".to_owned()));
        };
        let retained = retain_and_ensure_ab_defs(
            old_plan,
            old_root_comp,
            old_remap,
            &root_old_defs,
            new_plan,
            new_root_comp,
            pair_index,
            shared_surface,
            None,
            &[],
            live_exits,
            engine_next,
            preseeded,
            pool,
            &mut inst_writes,
        )?;
        retained_defs.push(retained);
        for (old_idx_u32, &new_idx_u32) in old_to_new_nested.iter() {
            if is_placed_node(new_plan, &new_nested, Some(new_idx_u32)) {
                continue;
            }
            let Some(old_node) = old_nested.get(old_idx_u32 as usize) else {
                continue;
            };
            let Some(old_ab_comp) = old_node_comps.get(old_idx_u32 as usize).copied().flatten() else {
                continue;
            };
            let Some(&new_ab_comp) = new_node_comps.get(new_idx_u32 as usize) else {
                continue;
            };
            let ep = engine_path_in(new_plan, &new_nested, Some(new_idx_u32));
            let ab_key = AbOwnerKey::Node(instance_id, Some(new_idx_u32));
            let node_old_defs = OldAbDefs {
                shared_defs: old_node.state.shared_defs.clone(),
                exit_defs: old_node.state.exit_defs.clone(),
                follow_defs: old_node.state.follow_defs.clone(),
                motion_defs: old_node.state.motion_defs.clone(),
            };
            let live_exits = live_exit_ids_by_ab
                .get(&ab_key)
                .and_then(|by_node| by_node.get(&Some(new_idx_u32)))
                .unwrap_or(&empty_exits);
            let preseeded_owned = if preseeded_shared_by_ab.contains_key(&ab_key) {
                None
            } else {
                Some(match_compatible_shared_defs(
                    old_t,
                    new_t,
                    old_remap,
                    &node_old_defs.shared_defs,
                    pair_index,
                    *engine_next,
                ))
            };
            let preseeded = preseeded_owned
                .as_ref()
                .or_else(|| preseeded_shared_by_ab.get(&ab_key))
                .unwrap_or(&empty_preseeded_shared);
            let Some(pool) = pooled_exit_defs.get_or_default(ab_key) else {
                return Err(AdoptRefused::MachineRejected("exit def pool capacity exceeded".to_owned()));
            };
            let retained = retain_and_ensure_ab_defs(
                old_plan,
                old_ab_comp,
                old_remap,
                &node_old_defs,
                new_plan,
                new_ab_comp,
                pair_index,
                shared_surface,
                Some(new_idx_u32),
                &ep,
                live_exits,
                engine_next,
                preseeded,
                pool,
                &mut inst_writes,
            )?;
            retained_defs.push(retained);
        }
    }

    Ok(ReconciledComponentTree {
        root_state: new_root_state,
        nested: new_nested,
        step3_batches: inst_writes.finish_batches(),
        groups: groups_for_inst,
        retained_defs,
    })
}

/// Assign contiguous machine IDs (`made_with`, `made[k]`, `shared_defs`,
/// `exit_defs`, `follow_defs`, `motion_defs`) across all reconciled content
/// groups on one page/board and build its flat bijective [`IdRemap`].
/// Returns `(remap, machine_next)`.
fn assign_page_groups(
    groups: &[(usize, AssignedContentGroup)],
    retained_defs: &[(usize, RetainedAbDefs)],
    after_creates: u64,
    is_empty_surface: bool,
    bottom_iv_idx: Option<usize>,
    instances: &mut [InstanceView],
) -> Result<(IdRemap, u64), AdoptRefused> {
    let mut machine_next = after_creates;
    let mut used_ranges: Vec<(u64, u64)> = Vec::new();
    let mut remap = IdRemap::default();

    // Track `shared_defs` already owned by mounted content groups so we only
    // reserve standalone single-ID ranges for unmounted/hidden retained
    // `shared_defs` (keeping mounted elements' contiguous ranges un-split!).
    let mut group_owned_shared_keys: EncodedSet<ElementObjectId> = EncodedSet::new();
    let mut group_owned_shared_ids: CompactSet<u64> = CompactSet::new();
    for (_, group) in groups {
        for &(def_key, e_id) in &group.shared_defs {
            group_owned_shared_keys.insert(def_key);
            group_owned_shared_ids.insert(e_id);
        }
    }

    // Reserve every retained parentless animation & unmounted shared
    // definition's full engine ID range up front so no content group claims an
    // overlapping machine range and every retained definition stays
    // identity-mapped `< machine_next`.
    for (_, defs) in retained_defs {
        for &(def_key, e_id) in &defs.shared_defs {
            if !group_owned_shared_keys.contains(&def_key)
                && !group_owned_shared_ids.contains(&e_id)
                && e_id > 0
                && let Some(end) = e_id.checked_add(1)
                && end <= machine_next
            {
                used_ranges.push((e_id, end));
            }
        }
        for &(_, _, base, count) in &defs.exit_defs {
            if base > 0
                && count > 0
                && let Some(end) = base.checked_add(count)
                && end <= machine_next
            {
                used_ranges.push((base, end));
            }
        }
        for &(_, _, base, count) in &defs.follow_defs {
            if base > 0
                && count > 0
                && let Some(end) = base.checked_add(count)
                && end <= machine_next
            {
                used_ranges.push((base, end));
            }
        }
        for &(_, base, count) in &defs.motion_defs {
            if base > 0
                && count > 0
                && let Some(end) = base.checked_add(count)
                && end <= machine_next
            {
                used_ranges.push((base, end));
            }
        }
    }

    for (iv_idx, group) in groups {
        let len = u64::try_from(group.live_ids.len())
            .map_err(|_| AdoptRefused::MachineRejected("content group size overflow".to_owned()))?;
        if len == 0 {
            continue;
        }
        let first_some = group
            .live_ids
            .iter()
            .enumerate()
            .find_map(|(i, opt)| opt.map(|id| (i, id)));
        let candidate_first = first_some
            .and_then(|(i, id)| u64::try_from(i).ok().and_then(|o| id.checked_sub(o)));
        let contiguous = candidate_first.is_some_and(|first| {
            first > 0
                && group.live_ids.iter().enumerate().all(|(i, opt)| match opt {
                    None => true,
                    Some(id) => u64::try_from(i).ok().and_then(|o| first.checked_add(o)) == Some(*id),
                })
        });
        let candidate_end = candidate_first.and_then(|f| f.checked_add(len));
        let overlaps = match (candidate_first, candidate_end) {
            (Some(first), Some(end)) => {
                end > machine_next || used_ranges.iter().any(|&(s, e)| first < e && s < end)
            }
            _ => true,
        };

        let base = if contiguous && !overlaps {
            let first = candidate_first.unwrap_or(0);
            if let Some(end) = candidate_end {
                used_ranges.push((first, end));
            }
            first
        } else {
            let b = machine_next;
            let end = b
                .checked_add(len)
                .ok_or_else(|| AdoptRefused::MachineRejected("machine ID space exhausted".to_owned()))?;
            machine_next = end;
            used_ranges.push((b, end));
            for (offset, opt_e_id) in group.live_ids.iter().enumerate() {
                if let Some(e_id) = *opt_e_id
                    && let Ok(off_u64) = u64::try_from(offset)
                    && let Some(m_id) = b.checked_add(off_u64)
                {
                    remap.insert(m_id, e_id)?;
                }
            }
            b
        };

        if let Some(iv) = instances.get_mut(*iv_idx) {
            let state_opt = match group.node {
                None => iv.state.as_mut(),
                Some(n) => iv.nested.get_mut(n as usize).map(|node| &mut node.state),
            };
            if let Some(st) = state_opt {
                match group.region_k {
                    None => st.made_with = Some(base),
                    Some(k) => {
                        if let Some(slot) = st.made.get_mut(k) {
                            *slot = Some(base);
                        }
                    }
                }
            }
        }

        if !group.shared_defs.is_empty() {
            let owner_state = if is_empty_surface {
                let target_iv = bottom_iv_idx.unwrap_or(*iv_idx);
                instances.get_mut(target_iv).and_then(|iv| iv.state.as_mut())
            } else {
                instances.get_mut(*iv_idx).and_then(|iv| match group.ab_owner_node {
                    None => iv.state.as_mut(),
                    Some(n) => iv.nested.get_mut(n as usize).map(|node| &mut node.state),
                })
            };
            if let Some(owner_st) = owner_state {
                for &(def_key, e_id) in &group.shared_defs {
                    let m_id = remap.to_machine(e_id);
                    if m_id > 0 && m_id < machine_next {
                        match owner_st.shared_defs.binary_search_by_key(&def_key, |(k, _)| *k) {
                            Ok(_) => {}
                            Err(pos) => owner_st.shared_defs.insert(pos, (def_key, m_id)),
                        }
                    }
                }
            }
        }
    }

    // Populate retained `exit_defs`, `follow_defs`, and `motion_defs` on each
    // artboard owner, verifying every part stays identity-mapped and in range.
    let range_identity_ok = |remap: &IdRemap, base: u64, count: u64, limit: u64| -> bool {
        if base == 0 || count == 0 {
            return false;
        }
        let Some(end) = base.checked_add(count) else {
            return false;
        };
        if end > limit {
            return false;
        }
        (0..count).all(|o| base.checked_add(o).is_some_and(|id| remap.to_machine(id) == id && remap.to_engine(id) == id))
    };

    for (iv_idx, defs) in retained_defs {
        let owner_state = if is_empty_surface {
            let target_iv = bottom_iv_idx.unwrap_or(*iv_idx);
            instances.get_mut(target_iv).and_then(|iv| iv.state.as_mut())
        } else {
            instances.get_mut(*iv_idx).and_then(|iv| match defs.ab_owner_node {
                None => iv.state.as_mut(),
                Some(n) => iv.nested.get_mut(n as usize).map(|node| &mut node.state),
            })
        };
        let Some(owner_st) = owner_state else { continue };
        for &(def_key, e_id) in &defs.shared_defs {
            if !group_owned_shared_keys.contains(&def_key)
                && !group_owned_shared_ids.contains(&e_id)
                && range_identity_ok(&remap, e_id, 1, machine_next)
            {
                match owner_st.shared_defs.binary_search_by_key(&def_key, |(k, _)| *k) {
                    Ok(_) => {}
                    Err(pos) => owner_st.shared_defs.insert(pos, (def_key, e_id)),
                }
            }
        }
        for &(exit_id, def_id, def_base, count) in &defs.exit_defs {
            if def_id > 0 && def_id < machine_next && range_identity_ok(&remap, def_base, count, machine_next) {
                match owner_st.exit_defs.binary_search_by_key(&exit_id, |(k, _)| *k) {
                    Ok(_) => {}
                    Err(pos) => owner_st.exit_defs.insert(pos, (exit_id, def_id)),
                }
            }
        }
        for &(follow_id, anim_id, def_base, count) in &defs.follow_defs {
            if anim_id > 0 && anim_id < machine_next && range_identity_ok(&remap, def_base, count, machine_next) {
                match owner_st.follow_defs.binary_search_by_key(&follow_id, |(k, _)| *k) {
                    Ok(_) => {}
                    Err(pos) => owner_st.follow_defs.insert(pos, (follow_id, anim_id)),
                }
            }
        }
        for &(motion_id, def_base, count) in &defs.motion_defs {
            if range_identity_ok(&remap, def_base, count, machine_next) {
                match owner_st.motion_defs.binary_search(&(motion_id, def_base)) {
                    Ok(_) => {}
                    Err(pos) => owner_st.motion_defs.insert(pos, (motion_id, def_base)),
                }
            }
        }
    }

    if !remap.is_bijective() {
        return Err(AdoptRefused::MachineRejected(
            "constructed page ID remap is not bijective".to_owned(),
        ));
    }
    Ok((remap, machine_next))
}

/// Adopt a standalone component view (`old_view`, `old_nested`) from `old_plan`
/// onto `new_plan` atomically, preserving live engine object IDs for paired
/// elements, emitting minimal scene [`Operation`]s (`Create`/`MoveId` before
/// `Drop`), and returning the updated `(view, nested, remap, next_engine_id,
/// operations)`.
///
/// Pure and atomic: inputs are borrowed immutably, so returning
/// `Err(AdoptRefused)` leaves the caller's state completely untouched.
#[allow(clippy::too_many_arguments)]
pub fn adopt_component_view(
    old_plan: &Plan,
    new_plan: &Plan,
    old_component: ComponentId,
    new_component: ComponentId,
    old_view: &ComponentView,
    old_nested: &[Nested],
    old_remap: &IdRemap,
    next_engine_id: u64,
    new_props: &[(u32, Value)],
    slot_policy: SlotAdoptionPolicy<'_>,
    env: Environment,
    place: Place,
    pairs: &[(ElementKey, ElementKey)],
) -> Result<AdoptedComponentView, AdoptRefused> {
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();

    if old_t.header.kind != new_t.header.kind {
        return Err(AdoptRefused::IncompatibleSurface(
            "plan kind changed between old and new plan".to_owned(),
        ));
    }
    if !old_remap.is_bijective() {
        return Err(AdoptRefused::MachineRejected(
            "existing ID remap is not bijective".to_owned(),
        ));
    }
    validate_nested_parent_order(old_nested)?;

    let old_root_name = old_t
        .components
        .get(old_component.index())
        .and_then(|c| old_t.string(c.name))
        .ok_or_else(|| AdoptRefused::MissingComponent("old root component missing".to_owned()))?;
    let new_root_name = new_t
        .components
        .get(new_component.index())
        .and_then(|c| new_t.string(c.name))
        .ok_or_else(|| AdoptRefused::MissingComponent("new root component missing".to_owned()))?;
    if old_root_name != new_root_name {
        return Err(AdoptRefused::MissingComponent(format!(
            "root component changed from `{old_root_name}` to `{new_root_name}`"
        )));
    }

    // 1. Validate element pairs and build name index into `new_plan`.
    let pair_index = validate_pairs(old_t, new_t, pairs)?;
    let new_idx = NewIndex::build(new_t);

    // 2. Establish a collision-free starting engine ID strictly above every
    // live object ID in `(old_view, old_nested)`, `old_remap`, and `next_engine_id`.
    let mut engine_next = next_engine_id
        .max(1)
        .max(old_remap.max_engine_id().saturating_add(1))
        .max(
            max_live_engine_id(old_plan, old_component, old_view, old_nested, old_remap)
                .saturating_add(1),
        );

    // 3. Reconcile root & nested component trees, staging causal-ordered writes
    // (`End` -> `Create` -> `MoveId` -> `Drop` -> `SetId`).
    let old_defs = OldAbDefs {
        shared_defs: old_view.shared_defs.clone(),
        exit_defs: old_view.exit_defs.clone(),
        follow_defs: old_view.follow_defs.clone(),
        motion_defs: old_view.motion_defs.clone(),
    };
    let mut pooled_shared_defs: EncodedMap<AbOwnerKey, EncodedMap<ElementObjectId, u64>> = EncodedMap::new();
    let mut pooled_exit_defs: EncodedMap<AbOwnerKey, EncodedMap<ExitAnimationId, (u64, u64, u64)>> = EncodedMap::new();
    let reconciled = reconcile_component_tree(
        old_plan,
        old_component,
        old_view,
        old_nested,
        old_remap,
        &old_defs,
        new_plan,
        new_component,
        &new_idx,
        &pair_index,
        new_props,
        true,
        slot_policy,
        &env,
        place,
        true,
        false,
        0,
        0,
        None,
        &mut engine_next,
        &mut pooled_shared_defs,
        &mut pooled_exit_defs,
    )?;

    // 4. Assign contiguous machine IDs and build the flat bijective `IdRemap`.
    let indexed_groups: Vec<(usize, AssignedContentGroup)> =
        reconciled.groups.into_iter().map(|g| (0usize, g)).collect();
    let indexed_retained: Vec<(usize, RetainedAbDefs)> =
        reconciled.retained_defs.into_iter().map(|d| (0usize, d)).collect();
    let mut single_instance = [InstanceView {
        instance: nux_machine::Instance(0),
        place,
        state: Some(reconciled.root_state),
        nested: reconciled.nested,
        next_id: engine_next,
        asleep: false,
    }];
    let (remap, machine_next) = assign_page_groups(
        &indexed_groups,
        &indexed_retained,
        engine_next,
        true,
        Some(0),
        &mut single_instance,
    )?;
    let [iv] = single_instance;
    let migrated_root = iv
        .state
        .ok_or_else(|| AdoptRefused::MachineRejected("missing migrated root state".to_owned()))?;
    let migrated_nested = iv.nested;

    // 5. Settle and reactively re-evaluate against `new_plan`.
    let (effective_props, effective_own, reevaluate_own) = match slot_policy {
        SlotAdoptionPolicy::PreserveLive => {
            let mut props_list = Vec::with_capacity(migrated_root.props.len());
            for (idx, val) in migrated_root.props.iter().enumerate() {
                if let Ok(pos) = u32::try_from(idx) {
                    props_list.push((pos, val.clone()));
                }
            }
            (props_list, Vec::new(), false)
        }
        SlotAdoptionPolicy::ReevaluateAtRest { overridden_own } => {
            let valid_props = filter_valid_props(new_t, new_component, new_props)?;
            let valid_own = filter_valid_own(new_t, new_component, overridden_own)?;
            (valid_props, valid_own, true)
        }
    };

    let (final_view, final_nested, step4_writes, final_next_id) = follow_component_view(
        new_plan,
        new_component,
        migrated_root,
        migrated_nested,
        machine_next,
        &effective_props,
        &effective_own,
        reevaluate_own,
        env,
        place,
    )
    .map_err(|_| AdoptRefused::MachineRejected("migrated component view failed to settle or evaluate on new plan".to_owned()))?;

    // 6. Lower Step 3 (structural/constant diff, already in engine ID space)
    // and Step 4 (reactive pass, translated via `remap`) as separate command
    // batches so reactive writes execute against the post-Batch-1 tree (zero
    // `BeingDropped` on rescued children and zero `DropNewObject`).
    let mut operations = Vec::new();
    for batch in &reconciled.step3_batches {
        if !batch.is_empty() {
            operations.extend(
                surface_operations(batch)
                    .map_err(|_| AdoptRefused::MachineRejected("failed to lower structural operations".to_owned()))?,
            );
        }
    }
    let step4_engine_writes = remap.translate_writes_to_engine(&step4_writes);
    if !step4_engine_writes.is_empty() {
        operations.extend(
            surface_operations(&step4_engine_writes)
                .map_err(|_| AdoptRefused::MachineRejected("failed to lower reactive operations".to_owned()))?,
        );
    }

    Ok(AdoptedComponentView {
        view: final_view,
        nested: final_nested,
        remap,
        next_engine_id: final_next_id,
        operations,
    })
}

/// Execute [`Session::adopt`] atomically.
pub(crate) fn adopt_session(
    session: &mut Session,
    plan: Plan,
    pairs: &[(ElementKey, ElementKey)],
) -> Result<Vec<Write>, AdoptRefused> {
    if session.ended.is_some() {
        return Err(AdoptRefused::SessionEnded);
    }
    if session.has_active_transitions() {
        return Err(AdoptRefused::IncompatibleSurface(
            "cannot adopt plan while an in-scene transition or leaving row is active".to_owned(),
        ));
    }
    let old_plan = &session.plan;
    let old_t = old_plan.tables();
    let new_t = plan.tables();

    // Plan-kind check.
    if old_t.header.kind != new_t.header.kind {
        return Err(AdoptRefused::IncompatibleSurface(
            "plan kind changed between old and new plan".to_owned(),
        ));
    }

    // 1. Validate `pairs`.
    let pair_index = validate_pairs(old_t, new_t, pairs)?;
    let new_idx = NewIndex::build(new_t);

    // 2. Migrate device-level metadata (`counts`, `marks`, `known`, `held`).
    let mut new_device = session.device.clone();
    new_device.disk.counts = migrate_counts(old_t, &session.device.disk.counts, &plan);
    *new_device.marks_mut() = migrate_marks(old_t, session.device.marks(), &plan, &new_idx);
    *new_device.known_mut() = migrate_known(old_t, session.device.known(), &new_idx)?;
    new_device.clear_held();
    let new_world_held = migrate_held_answers(old_t, &session.world.held, &new_idx);
    if let Some(old_given) = session.device.disk.given.as_ref() {
        let migrated_given = migrate_given_checkpoint(old_plan, old_given, &plan, &new_idx, &new_world_held, session.now)?;
        new_device.disk.given = Some(migrated_given);
    }

    let static_pictures: CompactSet<String> = plan
        .assets()
        .iter()
        .filter_map(|asset| match asset {
            SceneAsset::Picture { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect();
    let static_videos: CompactSet<String> = plan
        .assets()
        .iter()
        .filter_map(|asset| match asset {
            SceneAsset::Video { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect();

    // If no active record is running (never started or already ended), finish
    // cleanly without touching any live tree.
    let Some(old_record) = session.device.alive.copy.as_ref() else {
        new_device.alive.view.shared_surface = true;
        session.replace_plan(plan);
        session.device = new_device;
        session.world.held = new_world_held;
        session.static_pictures = static_pictures;
        session.static_videos = static_videos;
        session.id_remaps.clear();
        return Ok(Vec::new());
    };

    // 3. Migrate the live Record, preserving ephemeral `e.presented` marks and
    // recomputing presentation-dependent derives for surviving stack instances
    // before route prop evaluation and component reconciliation consume them.
    let mut new_record = migrate_record(old_plan, old_record, &plan, &new_idx)?;
    new_record
        .restore_settled_presentations(&plan, old_record.settled_presentations())
        .map_err(|_| AdoptRefused::MachineRejected("failed to recompute derives after restoring presentation settlement".to_owned()))?;

    if new_record.ended().is_some() {
        new_device.alive.copy = Some(new_record);
        new_device.alive.view = View {
            environment: session.device.alive.view.environment.clone(),
            shared_surface: true,
            ..View::default()
        };
        session.replace_plan(plan);
        session.device = new_device;
        session.world.held = new_world_held;
        session.static_pictures = static_pictures;
        session.static_videos = static_videos;
        session.id_remaps.clear();
        return Ok(Vec::new());
    }

    // 4. Migrate live InstanceViews grouped by native page.
    let old_stack = on_stack(Some(old_record));
    let new_stack = on_stack(Some(&new_record));
    let old_view = &session.device.alive.view;
    let env = old_view.environment.clone();

    let mut page_of_instance: CompactMap<u64, u64> = CompactMap::new();
    let mut page_engine_next: CompactMap<u64, u64> = CompactMap::new();
    for entry in &old_stack {
        let bottom = native_page(old_t, &old_stack, entry.instance).unwrap_or(entry.instance).0;
        page_of_instance.insert(entry.instance.0, bottom);
        let iv_next = old_view.of(entry.instance).map_or(1, |iv| iv.next_id);
        let flight_next = session.surface_flight_next_ids.get(&bottom).copied().unwrap_or(1);
        let old_remap = session.id_remaps.get(&bottom);
        let remap_max = old_remap.map_or(0, IdRemap::max_engine_id).saturating_add(1);
        let live_max = match (
            match entry.shown {
                MachineShown::Route(r) => old_t.routes.get(r.index()).map(|row| row.component),
                MachineShown::Entry(r) => old_t.stack_routes.get(r.index()).map(|row| row.component),
            },
            old_view.of(entry.instance),
        ) {
            (Some(comp), Some(iv)) => iv.state.as_ref().map_or(0, |st| {
                let identity = IdRemap::identity();
                max_live_engine_id(old_plan, comp, st, &iv.nested, old_remap.unwrap_or(&identity))
                    .saturating_add(1)
            }),
            _ => 0,
        };
        if let Some(cur) = page_engine_next.get_or_insert(bottom, 1) {
            *cur = (*cur).max(iv_next).max(flight_next).max(remap_max).max(live_max).max(1);
        }
    }

    let is_empty_surface = true;
    let mut old_page_defs: CompactMap<u64, OldAbDefs> = CompactMap::new();
    if is_empty_surface {
        for entry in &old_stack {
            let bottom = page_of_instance.get(&entry.instance.0).copied().unwrap_or(entry.instance.0);
            if let Some(st) = old_view.of(entry.instance).and_then(|iv| iv.state.as_ref())
                && let Some(merged) = old_page_defs.get_or_default(bottom)
            {
                for &(k, id) in &st.shared_defs {
                    if let Err(pos) = merged.shared_defs.binary_search_by_key(&k, |(ek, _)| *ek) {
                        merged.shared_defs.insert(pos, (k, id));
                    }
                }
                for &(k, id) in &st.exit_defs {
                    if let Err(pos) = merged.exit_defs.binary_search_by_key(&k, |(ek, _)| *ek) {
                        merged.exit_defs.insert(pos, (k, id));
                    }
                }
                for &(k, id) in &st.follow_defs {
                    if let Err(pos) = merged.follow_defs.binary_search_by_key(&k, |(ek, _)| *ek) {
                        merged.follow_defs.insert(pos, (k, id));
                    }
                }
                for &(k, base) in &st.motion_defs {
                    if let Err(pos) = merged.motion_defs.binary_search(&(k, base)) {
                        merged.motion_defs.insert(pos, (k, base));
                    }
                }
            }
        }
    }

    let mut new_instances: Vec<InstanceView> = Vec::with_capacity(new_stack.len());
    let mut per_instance_step3_batches: CompactMap<u64, Vec<Vec<Write>>> = CompactMap::new();
    let mut page_groups: CompactMap<u64, Vec<(usize, AssignedContentGroup)>> = CompactMap::new();
    let mut page_retained_defs: CompactMap<u64, Vec<(usize, RetainedAbDefs)>> = CompactMap::new();
    let mut pooled_shared_defs: EncodedMap<AbOwnerKey, EncodedMap<ElementObjectId, u64>> = EncodedMap::new();
    let mut pooled_exit_defs: EncodedMap<AbOwnerKey, EncodedMap<ExitAnimationId, (u64, u64, u64)>> = EncodedMap::new();
    let empty_old_defs = OldAbDefs::default();

    for (stack_idx, (old_entry, new_entry)) in old_stack.iter().zip(&new_stack).enumerate() {
        let instance = old_entry.instance;
        let bottom = page_of_instance.get(&instance.0).copied().unwrap_or(instance.0);
        let old_remap = session.id_remaps.get(&bottom).cloned().unwrap_or_default();
        let old_root_comp = match old_entry.shown {
            MachineShown::Route(r) => old_t.routes.get(r.index()).map(|row| row.component),
            MachineShown::Entry(r) => old_t.stack_routes.get(r.index()).map(|row| row.component),
        }
        .ok_or_else(|| AdoptRefused::MissingComponent("live root route component missing".to_owned()))?;
        let new_root_comp = match new_entry.shown {
            MachineShown::Route(r) => new_t.routes.get(r.index()).map(|row| row.component),
            MachineShown::Entry(r) => new_t.stack_routes.get(r.index()).map(|row| row.component),
        }
        .ok_or_else(|| AdoptRefused::MissingComponent("new root route component missing".to_owned()))?;

        let Some(old_iv) = old_view.of(instance) else {
            new_instances.push(InstanceView {
                instance,
                place: nux_machine::Place::default(),
                state: None,
                nested: Vec::new(),
                next_id: page_engine_next.get(&bottom).copied().unwrap_or(1),
                asleep: false,
            });
            continue;
        };

        let Some(old_root_state) = old_iv.state.as_ref() else {
            new_instances.push(InstanceView {
                instance,
                place: old_iv.place,
                state: None,
                nested: Vec::new(),
                next_id: page_engine_next.get(&bottom).copied().unwrap_or(1),
                asleep: old_iv.asleep,
            });
            continue;
        };

        let resolved_route_props = route_prop_values(&plan, &new_record, *new_entry);
        let (root_props_slice, root_props_known): (&[(u32, Value)], bool) = match resolved_route_props.as_deref() {
            Some(p) => (p, true),
            None => (&[], false),
        };
        let Some(engine_next) = page_engine_next.get_or_insert(bottom, 1) else {
            return Err(AdoptRefused::MachineRejected("page counter capacity exceeded".to_owned()));
        };
        let page_defs = old_page_defs.get(&bottom).unwrap_or(&empty_old_defs);
        let reconciled = reconcile_component_tree(
            old_plan,
            old_root_comp,
            old_root_state,
            &old_iv.nested,
            &old_remap,
            page_defs,
            &plan,
            new_root_comp,
            &new_idx,
            &pair_index,
            root_props_slice,
            root_props_known,
            SlotAdoptionPolicy::PreserveLive,
            &env,
            old_iv.place,
            is_empty_surface,
            true,
            instance.0,
            bottom,
            session.keyframes_holds.get(&instance.0),
            engine_next,
            &mut pooled_shared_defs,
            &mut pooled_exit_defs,
        )?;

        let has_new_surface_root = is_empty_surface
            && old_iv.asleep
            && reconciled.step3_batches.iter().flatten().any(|w| {
                matches!(
                    w,
                    Write::Create { at, parent: Some(ObjectRef::File(ObjectId(0))), .. }
                        | Write::MoveId { at, parent: ObjectRef::File(ObjectId(0)), .. }
                        if at.is_empty()
                )
            });
        per_instance_step3_batches.insert(instance.0, reconciled.step3_batches);
        new_instances.push(InstanceView {
            instance,
            place: old_iv.place,
            state: Some(reconciled.root_state),
            nested: reconciled.nested,
            next_id: *engine_next,
            asleep: old_iv.asleep && !has_new_surface_root,
        });
        for group in reconciled.groups {
            if let Some(list) = page_groups.get_or_default(bottom) {
                list.push((stack_idx, group));
            }
        }
        for defs in reconciled.retained_defs {
            if let Some(list) = page_retained_defs.get_or_default(bottom) {
                list.push((stack_idx, defs));
            }
        }
    }

    // 5. Assign contiguous machine IDs (`made_with`, `made[k]`) and build each
    // native page's `IdRemap`.
    let mut new_remaps: CompactMap<u64, IdRemap> = CompactMap::new();
    let mut page_final_next: CompactMap<u64, u64> = CompactMap::new();

    for (&bottom, &after_creates) in &page_engine_next {
        let bottom_iv_idx = new_instances
            .iter()
            .position(|iv| iv.instance.0 == bottom && iv.state.is_some());
        let empty_groups: &[(usize, AssignedContentGroup)] = &[];
        let groups = page_groups.get(&bottom).map_or(empty_groups, Vec::as_slice);
        let empty_retained: &[(usize, RetainedAbDefs)] = &[];
        let retained = page_retained_defs.get(&bottom).map_or(empty_retained, Vec::as_slice);
        let (remap, machine_next) = assign_page_groups(
            groups,
            retained,
            after_creates,
            is_empty_surface,
            bottom_iv_idx,
            &mut new_instances,
        )?;
        page_final_next.insert(bottom, machine_next);
        if !remap.is_empty() {
            new_remaps.insert(bottom, remap);
        }
    }

    // Synchronize `next_id` across every `InstanceView` on each page.
    for iv in &mut new_instances {
        let bottom = page_of_instance.get(&iv.instance.0).copied().unwrap_or(iv.instance.0);
        if let Some(&final_next) = page_final_next.get(&bottom) {
            iv.next_id = final_next;
        }
    }

    let migrated_view = View {
        instances: new_instances,
        left: Vec::new(),
        environment: env.clone(),
        shared_surface: true,
    };

    // 6. Verify `settle` accepts every live InstanceView without resetting it!
    let expected_live: Vec<bool> = migrated_view.instances.iter().map(|iv| iv.state.is_some()).collect();
    let settled_view = settle(&plan, &new_record, migrated_view);
    let settled_live: Vec<bool> = settled_view.instances.iter().map(|iv| iv.state.is_some()).collect();
    if expected_live != settled_live {
        return Err(AdoptRefused::MachineRejected(
            "migrated view did not settle against the new plan".to_owned(),
        ));
    }

    // 7. Run a pure reactive re-evaluation step (`EventKind::Environment` with
    // unchanged environment at the record's current clock) so all bindings,
    // props, regions, and motions re-evaluate cleanly against preserved state.
    let (final_record, final_view, step4_effects) = if new_record.entry().is_some() {
        let step_now = new_record.now().unwrap_or(session.now);
        let result = step(
            &plan,
            new_record,
            settled_view,
            Event {
                now: step_now,
                side: Side::Client,
                plan: plan.name(),
                generation: old_record.generation(),
                kind: EventKind::Environment { environment: env },
            },
        );
        if result.record.ended().is_some() {
            return Err(AdoptRefused::MachineRejected(
                "reactive view evaluation faulted on the new plan".to_owned(),
            ));
        }
        if session.is_standalone() && crate::session::step_invokes_server_extern(&plan, &result.effects, &result.record) {
            return Err(AdoptRefused::MachineRejected(
                "standalone session cannot adopt a plan that invokes a server extern".to_owned(),
            ));
        }
        if session.is_standalone() && result.effects.iter().any(|effect| matches!(effect, Effect::Call { .. })) {
            return Err(AdoptRefused::MachineRejected(
                "standalone session cannot adopt a plan whose reactive step issues calls".to_owned(),
            ));
        }
        (result.record, result.view, result.effects)
    } else {
        (new_record, settled_view, Vec::new())
    };

    // 8. Collect Step 3 (structural/constant diff, already in engine IDs) and
    // Step 4 (reactive re-evaluation, translated via `new_remaps` to engine IDs),
    // preserving page-wide allocation order: ALL structural batches across
    // every instance on the stack are lowered & queued BEFORE ANY Step 4
    // reactive batch (in exact `step4_effects` emission order)!
    let mut new_fields = nux_scene_driver::Fields::new();
    seed_live_fields(&plan, &new_stack, &final_view, &mut new_fields);
    let mut step4_ordered: Vec<(u64, Vec<Write>)> = Vec::new();
    let empty_remap = IdRemap::default();

    for effect in &step4_effects {
        let Effect::Scene { instance, writes } = effect else {
            continue;
        };
        if let Some(comp) = new_stack
            .iter()
            .find(|one| one.instance == *instance)
            .and_then(|one| nux_scene_driver::Stacked::component(one, new_t))
        {
            new_fields.surface_written(&plan, &final_view, comp, *instance, writes);
        }
        let bottom = page_of_instance.get(&instance.0).copied().unwrap_or(instance.0);
        let remap = new_remaps.get(&bottom).unwrap_or(&empty_remap);
        let translated = remap.translate_writes_to_engine(writes);
        if !translated.is_empty() {
            step4_ordered.push((instance.0, translated));
        }
    }

    // Build old ComponentId -> new ComponentId map before consuming `plan` so
    // `session.steps` remaps any recorded `Played::Move`/`Played::Carry`.
    let mut old_to_new_comp: EncodedMap<ComponentId, ComponentId> = EncodedMap::new();
    for (idx, comp) in old_t.components.iter().enumerate() {
        if let Ok(idx_u32) = u32::try_from(idx)
            && let Some(name) = old_t.string(comp.name)
            && let Some(new_comp) = new_idx.components.get(name)
        {
            old_to_new_comp.insert(ComponentId(idx_u32), new_comp);
        }
    }

    let overlay_context_for = |inst: nux_machine::Instance| -> (Option<u32>, Vec<u64>, Vec<u64>) {
        let overlay_z = overlay_row_z(plan.tables(), &new_stack, inst);
        let (existing_boxes, existing_styles) = if overlay_z.is_some() {
            overlay_root_ids_in_engine_space(&plan, &new_stack, &final_view, &new_remaps, inst)
        } else {
            (Vec::new(), Vec::new())
        };
        (overlay_z, existing_boxes, existing_styles)
    };

    // Lower ALL structural Step 3 batches across `&new_stack` first, then ALL
    // reactive Step 4 batches in exact `step4_effects` emission order, so both
    // `all_writes` and `surface_held_seq` preserve strict page-wide monotonic
    // ID allocation order!
    let mut per_instance_writes: CompactMap<u64, Vec<Write>> = CompactMap::new();
    let mut lowered_step3: Vec<(u64, Vec<Operation>)> = Vec::new();
    let mut lowered_step4: Vec<(u64, Vec<Operation>)> = Vec::new();
    let mut all_writes: Vec<Write> = Vec::new();

    for entry in &new_stack {
        let inst_id = entry.instance.0;
        let Some(batches) = per_instance_step3_batches.get(&inst_id) else {
            continue;
        };
        if batches.iter().all(Vec::is_empty) {
            continue;
        }
        let (overlay_z, existing_boxes, existing_styles) = overlay_context_for(entry.instance);
        let mut ops = Vec::new();
        for batch in batches {
            if batch.is_empty() {
                continue;
            }
            ops.extend(
                surface_row_operations_with_roots(batch, overlay_z, &existing_boxes, &existing_styles)
                    .map_err(|_| AdoptRefused::MachineRejected("failed to lower structural operations".to_owned()))?,
            );
            all_writes.extend(batch.iter().cloned());
            if let Some(list) = per_instance_writes.get_or_default(inst_id) {
                list.extend(batch.iter().cloned());
            }
        }
        if !ops.is_empty() {
            lowered_step3.push((inst_id, ops));
        }
    }

    for (inst_id, step4) in &step4_ordered {
        let (overlay_z, existing_boxes, existing_styles) = overlay_context_for(nux_machine::Instance(*inst_id));
        let ops = surface_row_operations_with_roots(step4, overlay_z, &existing_boxes, &existing_styles)
            .map_err(|_| AdoptRefused::MachineRejected("failed to lower reactive operations".to_owned()))?;
        all_writes.extend(step4.iter().cloned());
        if let Some(list) = per_instance_writes.get_or_default(*inst_id) {
            list.extend(step4.iter().cloned());
        }
        if !ops.is_empty() {
            lowered_step4.push((*inst_id, ops));
        }
    }

    let standalone_given = if final_record.ended().is_none() && session.is_standalone() {
        let given = final_record
            .clone()
            .give(&plan)
            .map_err(|_| AdoptRefused::MachineRejected("failed to snapshot standalone checkpoint".to_owned()))?;
        Some(given.save())
    } else {
        None
    };

    // 9. Commit atomically! Nothing below here can refuse.
    if final_record.ended().is_some() {
        new_device.disk.given = None;
    } else if let Some(given) = standalone_given {
        new_device.disk.given = Some(given);
    }
    new_device.alive.copy = Some(final_record);
    new_device.alive.view = final_view;

    let prev_plan = session.replace_plan(plan);
    session.device = new_device;
    session.world.held = new_world_held;
    session.static_pictures = static_pictures;
    session.static_videos = static_videos;
    // Collect dropped engine IDs per page so we preserve scroll/hover state
    // for paired objects that survived `adopt`, while dropping stale entries.
    let mut dropped_engine_ids: CompactMap<u64, CompactSet<u64>> = CompactMap::new();
    for entry in &new_stack {
        let inst_id = entry.instance.0;
        let bottom = native_page(session.plan.tables(), &new_stack, entry.instance).map_or(inst_id, |b| b.0);
        if let Some(writes) = per_instance_writes.get(&inst_id)
            && let Some(set) = dropped_engine_ids.get_or_default(bottom)
        {
            for w in writes {
                if let Write::Drop { id, .. } = w {
                    set.insert(*id);
                }
            }
        }
    }

    session.fields = new_fields;
    session.id_remaps = new_remaps;
    session.keyframes_holds.clear();
    session.scrub_defs.clear();
    session.hovered.retain(|page, h| {
        new_stack.iter().any(|e| e.instance.0 == *page)
            && new_stack.iter().any(|e| e.instance.0 == h.instance)
            && match h.target {
                nux_scene_driver::PressTarget::Created(id) => {
                    !dropped_engine_ids.get(page).is_some_and(|s| s.contains(&id))
                }
                nux_scene_driver::PressTarget::Loaded(_) => true,
            }
    });
    session.scroll_offsets.retain(|(page, eid), _| {
        new_stack.iter().any(|e| e.instance.0 == page)
            && !dropped_engine_ids.get(&page).is_some_and(|s| s.contains(&eid))
    });
    session.remap_steps(|c| old_to_new_comp.get(&c).copied());
    session.settled_presentations.retain(|id| new_stack.iter().any(|e| e.instance.0 == *id));
    session.unsettled_native_pages.retain(|id| new_stack.iter().any(|e| e.instance.0 == *id));
    session.pending_presentation_ends.retain(|inst| new_stack.iter().any(|e| e.instance == *inst));

    for (&bottom, &final_next) in &page_final_next {
        if let Some(entry) = session.surface_flight_next_ids.get_or_insert(bottom, 1) {
            *entry = (*entry).max(final_next);
        }
    }
    for entry in &new_stack {
        let inst_id = entry.instance.0;
        if let Some(writes) = per_instance_writes.get(&inst_id) {
            session.record_media_from_writes(inst_id, writes);
            if session.is_empty_surface() {
                session.record_surface_held_refs(inst_id, writes);
            }
        }
    }
    // Queue ALL Step 3 structural operations across every instance on the page
    // BEFORE ANY Step 4 reactive operations so `surface_held_seq` matches
    // exact page-wide ID allocation order.
    for (inst_id, ops) in lowered_step3.into_iter().chain(lowered_step4) {
        let count = ops.len();
        if let Some(held) = session.held.get_or_default(inst_id) {
            held.extend(ops);
        }
        if session.is_empty_surface()
            && let Some(seqs) = session.surface_held_seq.get_or_default(inst_id)
        {
            for _ in 0..count {
                session.surface_seq = session.surface_seq.saturating_add(1);
                seqs.push(session.surface_seq);
            }
        }
    }
    let _ = session.hold_islands();
    session.rebuild_peers_after_adopt(&prev_plan);

    Ok(all_writes)
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use primer_compile::{Header, compile_with_scene};
    use nux_machine::{CommandValue, Instance, ObjectRef, Write};
    use primer_plan::{ComponentId, Number, Plan, RowId, Value, encode_plan};
    use nux_scene_driver::{Operation, Phase, PressTarget};

    use crate::{AdoptRefused, ElementKey, Presentation, Session, SlotValue};

    struct Built {
        plan: Plan,
        plan_bytes: Vec<u8>,
        names: primer_plan::SceneNames,
    }

    fn build_empty(source: &str, _hearing_event: &str) -> Built {
        let files = [("main.pr", source)];
        let (plan, names, scene) = compile_with_scene(
            &files,
            "main",
            &Header {
                app: "app",
                experience: "adopt",
                version: 1,
            },
        )
        .unwrap_or_else(|refused| panic!("compile failed: {refused:#?}"));
        assert!(scene.file.is_empty(), "expected empty command-built surface");
        let plan_bytes = encode_plan(plan.tables()).expect("encode plan");
        Built {
            plan,
            plan_bytes,
            names,
        }
    }

    fn component_by_name(plan: &Plan, name: &str) -> ComponentId {
        let t = plan.tables();
        t.components
            .iter()
            .enumerate()
            .find_map(|(i, c)| (t.string(c.name) == Some(name)).then(|| ComponentId(u32::try_from(i).unwrap())))
            .unwrap_or_else(|| panic!("component `{name}` not found"))
    }

    /// ElementKey of the element with authored `id="..."` in `comp_name`.
    fn key_by_id(built: &Built, comp_name: &str, elem_id: &str) -> ElementKey {
        let comp = component_by_name(&built.plan, comp_name);
        let obj = built
            .names
            .object(comp, elem_id)
            .unwrap_or_else(|| panic!("object id `{elem_id}` not found in `{comp_name}`"));
        let (el, _pos) = built
            .plan
            .made_object(comp, obj)
            .unwrap_or_else(|| panic!("object `{elem_id}` not command-made"));
        let t = built.plan.tables();
        let first = t.elements.partition_point(|e| e.component < comp);
        ElementKey {
            component: comp,
            element: u32::try_from(el.index() - first).unwrap(),
        }
    }

    /// Live engine root object ID of element with authored `id="..."` on `pres`.
    fn live_id_by_authored(session: &Session, names: &primer_plan::SceneNames, pres: Presentation, comp_name: &str, elem_id: &str) -> u64 {
        let comp = component_by_name(session.plan(), comp_name);
        let obj = names
            .object(comp, elem_id)
            .unwrap_or_else(|| panic!("object id `{elem_id}` not found in `{comp_name}`"));
        let (el, pos) = session.plan().made_object(comp, obj).expect("made object");
        let iv = session.device().alive.view.of(Instance(pres.instance)).expect("instance view");
        let before = session.plan().instance_place(el).expect("instance place");
        let base = iv.state.as_ref().and_then(|s| s.made_with).expect("made_with");
        let machine_id = base + before + u64::from(pos);
        session.live_object_id(pres, machine_id)
    }

    /// Pair every element of every identically named component by index (for
    /// same-structure edits).
    fn pair_same_structure(old: &Built, new: &Built) -> Vec<(ElementKey, ElementKey)> {
        let old_t = old.plan.tables();
        let new_t = new.plan.tables();
        let mut pairs = Vec::new();
        for (oi, oc) in old_t.components.iter().enumerate() {
            let Some(name) = old_t.string(oc.name) else { continue };
            let Some(ni) = new_t.components.iter().position(|c| new_t.string(c.name) == Some(name)) else {
                continue;
            };
            let old_comp = ComponentId(u32::try_from(oi).unwrap());
            let new_comp = ComponentId(u32::try_from(ni).unwrap());
            let old_len = old_t.elements_of(old_comp).map_or(0, |s| s.len());
            let new_len = new_t.elements_of(new_comp).map_or(0, |s| s.len());
            assert_eq!(old_len, new_len, "expected same element count for `{name}`");
            for idx in 0..old_len {
                pairs.push((
                    ElementKey {
                        component: old_comp,
                        element: u32::try_from(idx).unwrap(),
                    },
                    ElementKey {
                        component: new_comp,
                        element: u32::try_from(idx).unwrap(),
                    },
                ));
            }
        }
        pairs
    }

    fn drain_round(session: &mut Session, page: Presentation) -> Vec<Operation> {
        let mut applied = Vec::new();
        session
            .round(page, true, &[], &mut |op| {
                applied.push(op.clone());
                true
            })
            .expect("round succeeds");
        applied
    }

    #[test]
    fn adopt_color_padding_text_change_preserves_multi_page_state_and_object_ids() {
        let src_v1 = r##"
routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  state taps = 0

  on opened
    open_home

  action open_home
    nav = push(nav, path("home"))

  action open_detail
    taps = taps + 1
    nav = push(nav, path("detail"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=open_detail) presentation="cover"
      if e.name == "detail"
        Detail presentation="sheet" swipe=none

component Home
  props
    go: action

  view
    column id="home_col"
      button id="go_btn" press=go
        text "Open Detail"

component Detail
  state counter = 0

  action inc
    counter = counter + 1

  view
    column id="card" padding=12 background-color=#112233
      text "Old Title" id="title"
      text `Count: ${counter}` id="count_label"
      button id="bump_btn" press=inc
        text "Bump"
"##;

        let src_v2 = r##"
routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  state taps = 0

  on opened
    open_home

  action open_home
    nav = push(nav, path("home"))

  action open_detail
    taps = taps + 1
    nav = push(nav, path("detail"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=open_detail) presentation="cover"
      if e.name == "detail"
        Detail presentation="sheet" swipe=none

component Home
  props
    go: action

  view
    column id="home_col"
      button id="go_btn" press=go
        text "Open Detail"

component Detail
  state counter = 0

  action inc
    counter = counter + 1

  view
    column id="card" padding=24 background-color=#445566
      text "New Title" id="title"
      text `Count: ${counter}` id="count_label"
      button id="bump_btn" press=inc
        text "Bump"
"##;

        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");

        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open v1");
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let home = session.presented(0).expect("home presented").presentation;
        drain_round(&mut session, home);

        // Navigate to Detail sheet and bump its local state 3 times.
        let go_btn_id = live_id_by_authored(&session, &v1.names, home, "Home", "go_btn");
        session
            .delivery()
            .unwrap()
            .scene_press(home, PressTarget::Created(go_btn_id), &[], 300)
            .unwrap();
        assert_eq!(session.presented_count(), 2);
        let detail = session.presented(1).expect("detail presented").presentation;
        drain_round(&mut session, detail);

        let card_id_before = live_id_by_authored(&session, &v1.names, detail, "Detail", "card");
        let title_id_before = live_id_by_authored(&session, &v1.names, detail, "Detail", "title");
        let bump_id_before = live_id_by_authored(&session, &v1.names, detail, "Detail", "bump_btn");

        for step_i in 0..3 {
            session
                .delivery()
                .unwrap()
                .scene_press(detail, PressTarget::Created(bump_id_before), &[], 400 + step_i * 10)
                .unwrap();
        }
        drain_round(&mut session, detail);

        assert_eq!(session.slot("taps"), Ok(SlotValue::Number(1.0)));
        assert_eq!(
            session.presentation_values(detail).unwrap().own,
            &[Value::Number(Number::new(3.0).unwrap())]
        );

        // Adopt v2 (color, padding, text changed on Detail).
        let pairs = pair_same_structure(&v1, &v2);
        let writes = session.adopt(v2.plan, &pairs).expect("adopt v2");

        // Multi-page stack, current page, root state, and component state survive intact!
        assert_eq!(session.presented_count(), 2);
        assert_eq!(session.top_route(), Some(("detail", detail.instance)));
        assert_eq!(session.slot("taps"), Ok(SlotValue::Number(1.0)));
        assert_eq!(
            session.presentation_values(detail).unwrap().own,
            &[Value::Number(Number::new(3.0).unwrap())]
        );

        // Zero Drop, Create, or MoveId — only minimal SetId writes!
        assert!(
            !writes
                .iter()
                .any(|w| matches!(w, Write::Drop { .. } | Write::Create { .. } | Write::MoveId { .. })),
            "expected only SetId writes, got: {writes:#?}"
        );
        assert!(
            writes
                .iter()
                .any(|w| matches!(w, Write::SetId { value: CommandValue::Text(t), .. } if t == "New Title")),
            "expected updated text SetId in {writes:#?}"
        );
        assert!(
            writes
                .iter()
                .any(|w| matches!(w, Write::SetId { value: CommandValue::Color(0xff44_5566), .. })),
            "expected updated background color SetId in {writes:#?}"
        );
        assert!(
            writes
                .iter()
                .any(|w| matches!(w, Write::SetId { value: CommandValue::Number(n), .. } if (*n - 24.0).abs() < 0.01)),
            "expected updated padding SetId in {writes:#?}"
        );

        // Paired elements kept their exact live engine object IDs!
        assert_eq!(live_id_by_authored(&session, &v2.names, detail, "Detail", "card"), card_id_before);
        assert_eq!(live_id_by_authored(&session, &v2.names, detail, "Detail", "title"), title_id_before);
        assert_eq!(live_id_by_authored(&session, &v2.names, detail, "Detail", "bump_btn"), bump_id_before);

        // Queued operations drain cleanly in `round` and pressing bump_btn at its
        // original live engine ID still increments preserved state to 4!
        assert!(session.holds_writes(detail).unwrap());
        let ops = drain_round(&mut session, detail);
        assert!(!ops.is_empty());

        session
            .delivery()
            .unwrap()
            .scene_press(detail, PressTarget::Created(bump_id_before), &[], 500)
            .unwrap();
        assert_eq!(
            session.presentation_values(detail).unwrap().own,
            &[Value::Number(Number::new(4.0).unwrap())]
        );
    }

    #[test]
    fn adopt_add_reorder_delete_emits_create_move_drop_preserving_sibling_ids_and_state() {
        let src_v1 = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state count = 0
  action inc
    count = count + 1
  view
    column id="col"
      text "First" id="a"
      text "Second" id="b"
      button id="btn" press=inc
        text `Tap ${count}` id="btn_text"
"##;

        // v2: ADD `text "Added" id="added"` between `a` and `b`.
        let src_v2_add = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state count = 0
  action inc
    count = count + 1
  view
    column id="col"
      text "First" id="a"
      text "Added" id="added"
      text "Second" id="b"
      button id="btn" press=inc
        text `Tap ${count}` id="btn_text"
"##;

        // v3: REORDER `b` before `a`.
        let src_v3_reorder = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state count = 0
  action inc
    count = count + 1
  view
    column id="col"
      text "Second" id="b"
      text "First" id="a"
      text "Added" id="added"
      button id="btn" press=inc
        text `Tap ${count}` id="btn_text"
"##;

        // v4: DELETE `added`.
        let src_v4_delete = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state count = 0
  action inc
    count = count + 1
  view
    column id="col"
      text "Second" id="b"
      text "First" id="a"
      button id="btn" press=inc
        text `Tap ${count}` id="btn_text"
"##;

        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2_add, "opened");
        let v3 = build_empty(src_v3_reorder, "opened");
        let v4 = build_empty(src_v4_delete, "opened");

        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open v1");
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let main = session.presented(0).unwrap().presentation;
        drain_round(&mut session, main);

        let root_id = live_id_by_authored(&session, &v1.names, main, "Main", "col");
        let a_id = live_id_by_authored(&session, &v1.names, main, "Main", "a");
        let b_id = live_id_by_authored(&session, &v1.names, main, "Main", "b");
        let btn_id = live_id_by_authored(&session, &v1.names, main, "Main", "btn");

        // Increment state to 2 before structural edits.
        for i in 0..2 {
            session
                .delivery()
                .unwrap()
                .scene_press(main, PressTarget::Created(btn_id), &[], 300 + i * 10)
                .unwrap();
        }
        drain_round(&mut session, main);
        assert_eq!(
            session.presentation_values(main).unwrap().own,
            &[Value::Number(Number::new(2.0).unwrap())]
        );

        // Precompute element pairs across all three chained structural edits.
        let pairs_1_2 = vec![
            (key_by_id(&v1, "Main", "col"), key_by_id(&v2, "Main", "col")),
            (key_by_id(&v1, "Main", "a"), key_by_id(&v2, "Main", "a")),
            (key_by_id(&v1, "Main", "b"), key_by_id(&v2, "Main", "b")),
            (key_by_id(&v1, "Main", "btn"), key_by_id(&v2, "Main", "btn")),
            (key_by_id(&v1, "Main", "btn_text"), key_by_id(&v2, "Main", "btn_text")),
        ];
        let pairs_2_3 = vec![
            (key_by_id(&v2, "Main", "col"), key_by_id(&v3, "Main", "col")),
            (key_by_id(&v2, "Main", "a"), key_by_id(&v3, "Main", "a")),
            (key_by_id(&v2, "Main", "added"), key_by_id(&v3, "Main", "added")),
            (key_by_id(&v2, "Main", "b"), key_by_id(&v3, "Main", "b")),
            (key_by_id(&v2, "Main", "btn"), key_by_id(&v3, "Main", "btn")),
            (key_by_id(&v2, "Main", "btn_text"), key_by_id(&v3, "Main", "btn_text")),
        ];
        let pairs_3_4 = vec![
            (key_by_id(&v3, "Main", "col"), key_by_id(&v4, "Main", "col")),
            (key_by_id(&v3, "Main", "b"), key_by_id(&v4, "Main", "b")),
            (key_by_id(&v3, "Main", "a"), key_by_id(&v4, "Main", "a")),
            (key_by_id(&v3, "Main", "btn"), key_by_id(&v4, "Main", "btn")),
            (key_by_id(&v3, "Main", "btn_text"), key_by_id(&v4, "Main", "btn_text")),
        ];

        // --- Step A: ADD element `added` between `a` and `b` ---
        let writes_add = session.adopt(v2.plan, &pairs_1_2).expect("adopt add");
        assert!(
            writes_add.iter().any(|w| matches!(
                w,
                Write::Create { parent: Some(ObjectRef::Id(p)), after: Some(ObjectRef::Id(after)), .. }
                    if *p == root_id && *after == a_id
            )),
            "expected Create for `added` under root after `a`, got: {writes_add:#?}"
        );
        assert!(
            !writes_add.iter().any(|w| matches!(w, Write::Drop { .. } | Write::MoveId { .. })),
            "unexpected Drop/MoveId on pure add: {writes_add:#?}"
        );
        assert_eq!(live_id_by_authored(&session, &v2.names, main, "Main", "col"), root_id);
        assert_eq!(live_id_by_authored(&session, &v2.names, main, "Main", "a"), a_id);
        assert_eq!(live_id_by_authored(&session, &v2.names, main, "Main", "b"), b_id);
        assert_eq!(live_id_by_authored(&session, &v2.names, main, "Main", "btn"), btn_id);
        let added_id = live_id_by_authored(&session, &v2.names, main, "Main", "added");
        drain_round(&mut session, main);

        // Original `btn_id` still works after non-contiguous remap!
        session
            .delivery()
            .unwrap()
            .scene_press(main, PressTarget::Created(btn_id), &[], 400)
            .unwrap();
        assert_eq!(
            session.presentation_values(main).unwrap().own,
            &[Value::Number(Number::new(3.0).unwrap())]
        );
        drain_round(&mut session, main);

        // --- Step B: REORDER `b` before `a` ---
        let writes_move = session.adopt(v3.plan, &pairs_2_3).expect("adopt reorder");
        assert!(
            writes_move.iter().any(|w| matches!(
                w,
                Write::MoveId { id, parent: ObjectRef::Id(p), after: None, .. }
                    if *id == b_id && *p == root_id
            )),
            "expected MoveId moving `b` to first child of root, got: {writes_move:#?}"
        );
        assert!(
            !writes_move.iter().any(|w| matches!(w, Write::Drop { .. } | Write::Create { .. })),
            "unexpected Drop/Create on pure reorder: {writes_move:#?}"
        );
        assert_eq!(live_id_by_authored(&session, &v3.names, main, "Main", "a"), a_id);
        assert_eq!(live_id_by_authored(&session, &v3.names, main, "Main", "b"), b_id);
        assert_eq!(live_id_by_authored(&session, &v3.names, main, "Main", "added"), added_id);
        assert_eq!(live_id_by_authored(&session, &v3.names, main, "Main", "btn"), btn_id);
        drain_round(&mut session, main);

        // Pressing `btn_id` still increments count to 4!
        session
            .delivery()
            .unwrap()
            .scene_press(main, PressTarget::Created(btn_id), &[], 500)
            .unwrap();
        assert_eq!(
            session.presentation_values(main).unwrap().own,
            &[Value::Number(Number::new(4.0).unwrap())]
        );
        drain_round(&mut session, main);

        // --- Step C: DELETE `added` ---
        let writes_drop = session.adopt(v4.plan, &pairs_3_4).expect("adopt delete");
        assert!(
            writes_drop.iter().any(|w| matches!(w, Write::Drop { id, .. } if *id == added_id)),
            "expected Drop for `added` ({added_id}), got: {writes_drop:#?}"
        );
        assert!(
            !writes_drop.iter().any(|w| matches!(w, Write::Create { .. } | Write::MoveId { .. })),
            "unexpected Create/MoveId on pure delete: {writes_drop:#?}"
        );
        assert_eq!(live_id_by_authored(&session, &v4.names, main, "Main", "a"), a_id);
        assert_eq!(live_id_by_authored(&session, &v4.names, main, "Main", "b"), b_id);
        assert_eq!(live_id_by_authored(&session, &v4.names, main, "Main", "btn"), btn_id);
        drain_round(&mut session, main);

        // Still playable after 3 chained structural adoptions!
        session
            .delivery()
            .unwrap()
            .scene_press(main, PressTarget::Created(btn_id), &[], 600)
            .unwrap();
        assert_eq!(
            session.presentation_values(main).unwrap().own,
            &[Value::Number(Number::new(5.0).unwrap())]
        );
    }

    #[test]
    fn adopt_reactive_expression_reevaluates_against_preserved_state() {
        let src_v1 = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state count = 0
  action inc
    count = count + 1
  view
    column id="col"
      text `Count: ${count}` id="label"
      button id="btn" press=inc
        text "Add"
"##;

        let src_v2 = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state count = 0
  action inc
    count = count + 1
  view
    column id="col"
      text `Total: ${count}` id="label"
      button id="btn" press=inc
        text "Add"
"##;

        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");

        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open");
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let main = session.presented(0).unwrap().presentation;
        drain_round(&mut session, main);

        let btn_id = live_id_by_authored(&session, &v1.names, main, "Main", "btn");
        for i in 0..3 {
            session
                .delivery()
                .unwrap()
                .scene_press(main, PressTarget::Created(btn_id), &[], 300 + i * 10)
                .unwrap();
        }
        drain_round(&mut session, main);

        let pairs = pair_same_structure(&v1, &v2);
        let writes = session.adopt(v2.plan, &pairs).expect("adopt reactive");
        assert!(
            !writes
                .iter()
                .any(|w| matches!(w, Write::Drop { .. } | Write::Create { .. } | Write::MoveId { .. })),
            "expected only SetId writes for reactive expression update, got: {writes:#?}"
        );
        assert!(
            writes
                .iter()
                .any(|w| matches!(w, Write::SetId { value: CommandValue::Text(t), .. } if t == "Total: 3")),
            "expected re-evaluated reactive text `Total: 3`, got: {writes:#?}"
        );
    }

    #[test]
    fn adopt_refuses_incompatible_changes_atomically_leaving_session_playable() {
        let src_v1 = r##"
routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  state taps = 0
  on opened
    open_home
  action open_home
    nav = push(nav, path("home"))
  action open_detail
    taps = taps + 1
    nav = push(nav, path("detail"))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=open_detail) presentation="cover"
      if e.name == "detail"
        Detail presentation="sheet" swipe=none

component Home
  props
    go: action
  view
    column id="home_col"
      button id="go_btn" press=go
        text "Home"

component Detail
  state counter = 0
  action inc
    counter = counter + 1
  view
    column id="card"
      text `Count: ${counter}` id="label"
      button id="btn" press=inc
        text "Inc"
"##;

        // Incompatible: Detail's `counter` state changed from number to text.
        let src_bad_own_type = r##"
routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  state taps = 0
  on opened
    open_home
  action open_home
    nav = push(nav, path("home"))
  action open_detail
    taps = taps + 1
    nav = push(nav, path("detail"))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=open_detail) presentation="cover"
      if e.name == "detail"
        Detail presentation="sheet" swipe=none

component Home
  props
    go: action
  view
    column id="home_col"
      button id="go_btn" press=go
        text "Home"

component Detail
  state counter = "zero"
  action inc
    counter = "one"
  view
    column id="card"
      text `Count: ${counter}` id="label"
      button id="btn" press=inc
        text "Inc"
"##;

        // Incompatible: root `taps` state changed from number to text.
        let src_bad_root_type = r##"
routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  state taps = "none"
  on opened
    open_home
  action open_home
    nav = push(nav, path("home"))
  action open_detail
    taps = "one"
    nav = push(nav, path("detail"))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=open_detail) presentation="cover"
      if e.name == "detail"
        Detail presentation="sheet" swipe=none

component Home
  props
    go: action
  view
    column id="home_col"
      button id="go_btn" press=go
        text "Home"

component Detail
  state counter = 0
  action inc
    counter = counter + 1
  view
    column id="card"
      text `Count: ${counter}` id="label"
      button id="btn" press=inc
        text "Inc"
"##;

        // Incompatible: live route/component `Detail` removed.
        let src_missing_comp = r##"
routes nav
  home "/"

event client opened()

component App
  state taps = 0
  on opened
    open_home
  action open_home
    taps = taps + 1
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home presentation="cover"

component Home
  view
    column id="home_col"
      text "Home"
"##;

        let v1 = build_empty(src_v1, "opened");
        let bad_own = build_empty(src_bad_own_type, "opened");
        let bad_root = build_empty(src_bad_root_type, "opened");
        let missing = build_empty(src_missing_comp, "opened");

        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open");
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let home = session.presented(0).unwrap().presentation;
        drain_round(&mut session, home);
        let go_btn_id = live_id_by_authored(&session, &v1.names, home, "Home", "go_btn");
        session
            .delivery()
            .unwrap()
            .scene_press(home, PressTarget::Created(go_btn_id), &[], 250)
            .unwrap();
        let detail = session.presented(1).unwrap().presentation;
        drain_round(&mut session, detail);

        let btn_id = live_id_by_authored(&session, &v1.names, detail, "Detail", "btn");
        session
            .delivery()
            .unwrap()
            .scene_press(detail, PressTarget::Created(btn_id), &[], 300)
            .unwrap();
        drain_round(&mut session, detail);
        assert_eq!(
            session.presentation_values(detail).unwrap().own,
            &[Value::Number(Number::new(1.0).unwrap())]
        );

        // 1. Refused: component state field type changed incompatibly.
        let pairs_own = pair_same_structure(&v1, &bad_own);
        let err = session
            .adopt(bad_own.plan, &pairs_own)
            .expect_err("must refuse incompatible component state field type");
        assert!(matches!(err, AdoptRefused::IncompatibleState(_)), "got: {err:?}");

        // 2. Refused: root state field type changed incompatibly.
        let pairs_root = pair_same_structure(&v1, &bad_root);
        let err = session
            .adopt(bad_root.plan, &pairs_root)
            .expect_err("must refuse incompatible root state field type");
        assert!(matches!(err, AdoptRefused::IncompatibleState(_)), "got: {err:?}");

        // 3. Refused: live component/route removed.
        let err = session
            .adopt(missing.plan, &[])
            .expect_err("must refuse missing live component/route");
        assert!(matches!(err, AdoptRefused::MissingComponent(_)), "got: {err:?}");

        // 4. Refused: malformed pairs (duplicate old key & duplicate new key).
        let v1_again = build_empty(src_v1, "opened");
        let k0 = key_by_id(&v1, "Detail", "card");
        let k1 = key_by_id(&v1, "Detail", "label");
        let err = session
            .adopt(v1_again.plan, &[(k0, k0), (k0, k1)])
            .expect_err("must refuse duplicate old key");
        assert!(matches!(err, AdoptRefused::MalformedPairs(_)), "got: {err:?}");

        let v1_again2 = build_empty(src_v1, "opened");
        let err = session
            .adopt(v1_again2.plan, &[(k0, k0), (k1, k0)])
            .expect_err("must refuse duplicate new key");
        assert!(matches!(err, AdoptRefused::MalformedPairs(_)), "got: {err:?}");

        // Session remained 100% atomic and playable on v1!
        assert!(session.record_open());
        assert_eq!(session.presented_count(), 2);
        assert_eq!(session.top_route(), Some(("detail", detail.instance)));
        assert_eq!(session.slot("taps"), Ok(SlotValue::Number(1.0)));
        assert_eq!(
            session.presentation_values(detail).unwrap().own,
            &[Value::Number(Number::new(1.0).unwrap())]
        );
        session
            .delivery()
            .unwrap()
            .scene_press(detail, PressTarget::Created(btn_id), &[], 400)
            .unwrap();
        assert_eq!(
            session.presentation_values(detail).unwrap().own,
            &[Value::Number(Number::new(2.0).unwrap())]
        );
    }

    #[test]
    fn adopt_preserves_nested_component_state_and_running_timer() {
        let src_v1 = r##"
routes nav
  main "/"

event client opened()

component App
  state armed = true persist
  state fired = 0 persist

  on opened
    open_main

  task reminder  when armed
    after(5000ms, mark_fired)

  action open_main
    nav = push(nav, path("main"))

  action mark_fired
    fired = fired + 1
    armed = false

  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  view
    column id="col"
      Card

component Card
  state clicks = 0
  action tap
    clicks = clicks + 1
  view
    column id="card_box" background-color=#222222
      text `Clicks: ${clicks}` id="clicks_text"
      button id="card_btn" press=tap
        text "Tap"
"##;

        let src_v2 = r##"
routes nav
  main "/"

event client opened()

component App
  state armed = true persist
  state fired = 0 persist

  on opened
    open_main

  task reminder  when armed
    after(5000ms, mark_fired)

  action open_main
    nav = push(nav, path("main"))

  action mark_fired
    fired = fired + 1
    armed = false

  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  view
    column id="col"
      Card

component Card
  state clicks = 0
  action tap
    clicks = clicks + 1
  view
    column id="card_box" background-color=#8899aa
      text `Clicks: ${clicks}` id="clicks_text"
      button id="card_btn" press=tap
        text "Tap"
"##;

        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");

        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open");
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let main = session.presented(0).unwrap().presentation;
        drain_round(&mut session, main);

        // Verify timer is armed for t = 200 + 5000 = 5200.
        assert_eq!(session.wake_asked(), Some(5200));

        // Find Card's button live engine ID from nested[0].
        let card_comp = component_by_name(&v1.plan, "Card");
        let card_btn_obj = v1.names.object(card_comp, "card_btn").expect("card_btn");
        let (card_btn_el, card_btn_pos) = v1.plan.made_object(card_comp, card_btn_obj).expect("made");
        let card_iv = session.device().alive.view.of(Instance(main.instance)).unwrap();
        let card_base = card_iv.nested[0].state.made_with.expect("card made_with");
        let card_btn_id = card_base + v1.plan.instance_place(card_btn_el).unwrap() + u64::from(card_btn_pos);

        // Tap inside nested Card twice.
        session
            .delivery()
            .unwrap()
            .scene_press(main, PressTarget::Created(card_btn_id), &[], 300)
            .unwrap();
        session
            .delivery()
            .unwrap()
            .scene_press(main, PressTarget::Created(card_btn_id), &[], 310)
            .unwrap();
        drain_round(&mut session, main);
        assert_eq!(
            session.nested_values(main, 0).unwrap().own,
            &[Value::Number(Number::new(2.0).unwrap())]
        );

        // Adopt v2 (background color changed on nested Card).
        let pairs = pair_same_structure(&v1, &v2);
        let writes = session.adopt(v2.plan, &pairs).expect("adopt nested");

        assert!(
            !writes
                .iter()
                .any(|w| matches!(w, Write::Drop { .. } | Write::Create { .. } | Write::MoveId { .. })),
            "expected only SetId writes for nested color edit, got: {writes:#?}"
        );
        assert!(
            writes
                .iter()
                .any(|w| matches!(w, Write::SetId { value: CommandValue::Color(0xff88_99aa), .. })),
            "expected nested background color update, got: {writes:#?}"
        );

        // Nested Card state AND running timer wake are both preserved!
        assert_eq!(
            session.nested_values(main, 0).unwrap().own,
            &[Value::Number(Number::new(2.0).unwrap())]
        );
        assert_eq!(session.wake_asked(), Some(5200));

        // Firing the preserved wake at t = 5200 still runs the task!
        session.delivery().unwrap().wake(5200).unwrap();
        assert_eq!(session.slot("fired"), Ok(SlotValue::Number(1.0)));
    }

    /// UNIV-8373 P1 #1: Unwrapping `col -> wrapper -> label` to `col -> label`
    /// and replacing `col -> old_wrap -> label` with `col -> new_wrap -> label`
    /// must emit `Create` and `MoveId` BEFORE `Drop(old_wrap)` so reparented
    /// paired descendants survive with their live engine object IDs.
    #[test]
    fn adopt_unwrap_and_replace_container_emits_create_and_move_before_drop() {
        let src_v1_wrapped = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  view
    column id="col"
      box id="old_wrap"
        text "Survive" id="label"
"##;

        let src_v2_unwrapped = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  view
    column id="col"
      text "Survive" id="label"
"##;

        let src_v3_wrapped_again = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  view
    column id="col"
      box id="wrap_a"
        text "Survive" id="label"
"##;

        let src_v4_replaced = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  view
    column id="col"
      box id="wrap_b" padding=16
        text "Survive" id="label"
"##;

        let v1 = build_empty(src_v1_wrapped, "opened");
        let v2 = build_empty(src_v2_unwrapped, "opened");
        let v3 = build_empty(src_v3_wrapped_again, "opened");
        let v4 = build_empty(src_v4_replaced, "opened");

        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open");
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let main = session.presented(0).unwrap().presentation;
        drain_round(&mut session, main);

        let col_id = live_id_by_authored(&session, &v1.names, main, "Main", "col");
        let old_wrap_id = live_id_by_authored(&session, &v1.names, main, "Main", "old_wrap");
        let label_id = live_id_by_authored(&session, &v1.names, main, "Main", "label");

        // Precompute element pairs across all three chained adoptions before moves.
        let pairs_1_2 = vec![
            (key_by_id(&v1, "Main", "col"), key_by_id(&v2, "Main", "col")),
            (key_by_id(&v1, "Main", "label"), key_by_id(&v2, "Main", "label")),
        ];
        let pairs_2_3 = vec![
            (key_by_id(&v2, "Main", "col"), key_by_id(&v3, "Main", "col")),
            (key_by_id(&v2, "Main", "label"), key_by_id(&v3, "Main", "label")),
        ];
        let pairs_3_4 = vec![
            (key_by_id(&v3, "Main", "col"), key_by_id(&v4, "Main", "col")),
            (key_by_id(&v3, "Main", "label"), key_by_id(&v4, "Main", "label")),
        ];

        // Part A: Unwrap `old_wrap` around paired `label`.
        let writes_unwrap = session.adopt(v2.plan, &pairs_1_2).expect("adopt unwrap");
        let move_pos = writes_unwrap
            .iter()
            .position(|w| matches!(w, Write::MoveId { id, parent: ObjectRef::Id(p), .. } if *id == label_id && *p == col_id))
            .unwrap_or_else(|| panic!("expected MoveId rescuing label into col, got: {writes_unwrap:#?}"));
        let drop_pos = writes_unwrap
            .iter()
            .position(|w| matches!(w, Write::Drop { id, .. } if *id == old_wrap_id))
            .unwrap_or_else(|| panic!("expected Drop(old_wrap), got: {writes_unwrap:#?}"));
        assert!(
            move_pos < drop_pos,
            "MoveId ({move_pos}) MUST precede Drop(old_wrap) ({drop_pos}): {writes_unwrap:#?}"
        );
        assert_eq!(live_id_by_authored(&session, &v2.names, main, "Main", "label"), label_id);
        drain_round(&mut session, main);

        // Wrap `label` in `wrap_a`, then replace `wrap_a` with `wrap_b`.
        session.adopt(v3.plan, &pairs_2_3).expect("adopt wrap_a");
        let wrap_a_id = live_id_by_authored(&session, &v3.names, main, "Main", "wrap_a");
        assert_eq!(live_id_by_authored(&session, &v3.names, main, "Main", "label"), label_id);
        drain_round(&mut session, main);

        // Part B: Replace `wrap_a` with `wrap_b` around paired `label`.
        let writes_replace = session.adopt(v4.plan, &pairs_3_4).expect("adopt replace");
        let wrap_b_id = live_id_by_authored(&session, &v4.names, main, "Main", "wrap_b");
        assert_eq!(live_id_by_authored(&session, &v4.names, main, "Main", "label"), label_id);
        let create_pos = writes_replace
            .iter()
            .position(|w| matches!(w, Write::Create { id, .. } if *id == wrap_b_id))
            .unwrap_or_else(|| panic!("expected Create(wrap_b), got: {writes_replace:#?}"));
        let move_pos = writes_replace
            .iter()
            .position(|w| matches!(w, Write::MoveId { id, parent: ObjectRef::Id(p), .. } if *id == label_id && *p == wrap_b_id))
            .unwrap_or_else(|| panic!("expected MoveId rescuing label into wrap_b, got: {writes_replace:#?}"));
        let drop_pos = writes_replace
            .iter()
            .position(|w| matches!(w, Write::Drop { id, .. } if *id == wrap_a_id))
            .unwrap_or_else(|| panic!("expected Drop(wrap_a), got: {writes_replace:#?}"));
        assert!(
            create_pos < move_pos && move_pos < drop_pos,
            "expected Create ({create_pos}) < MoveId ({move_pos}) < Drop ({drop_pos}): {writes_replace:#?}"
        );
    }

    /// UNIV-8373 P1 #2: Adopting an unrelated sibling edit while a live `input`
    /// is unchanged must preserve `session.fields` tracking, keep the `input`
    /// island in `session.islands(...)`, and accept subsequent `Delivery::control`
    /// / `Delivery::scene_field_press` edits.
    #[test]
    fn adopt_preserves_fields_and_islands_for_unchanged_live_input() {
        let src_v1 = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state name = ""
  action rename(v: string)
    name = v
  view
    column id="col"
      text "Old Heading" id="heading"
      input id="name_field" value=name change=rename label="Name"
"##;

        let src_v2 = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state name = ""
  action rename(v: string)
    name = v
  view
    column id="col"
      text "New Heading" id="heading"
      input id="name_field" value=name change=rename label="Name"
"##;

        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");

        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open");
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let main = session.presented(0).unwrap().presentation;
        drain_round(&mut session, main);

        let field_before = {
            let islands: Vec<_> = session.islands(main).expect("islands before").collect();
            assert_eq!(islands.len(), 1);
            islands[0].field
        };
        session
            .delivery()
            .unwrap()
            .control(main, &[], field_before, crate::Control::Change("Alice"), 300)
            .unwrap();
        drain_round(&mut session, main);
        assert_eq!(
            session.presentation_values(main).unwrap().own,
            &[Value::text("Alice")]
        );

        // Adopt v2: only `heading` text changed; `input` is untouched.
        let pairs = pair_same_structure(&v1, &v2);
        let writes = session.adopt(v2.plan, &pairs).expect("adopt");
        assert!(
            !writes.iter().any(|w| matches!(w, Write::Drop { .. } | Write::Create { .. })),
            "expected only SetId for sibling heading edit, got: {writes:#?}"
        );
        drain_round(&mut session, main);

        // The unchanged `input` island MUST still be exposed with its preserved target!
        let field_after = {
            let islands: Vec<_> = session.islands(main).expect("islands after").collect();
            assert_eq!(islands.len(), 1, "unchanged live input island must survive adopt");
            islands[0].field
        };
        assert_eq!(field_after, field_before);

        // Delivering a new field edit via `Delivery::control` MUST succeed!
        session
            .delivery()
            .unwrap()
            .control(main, &[], field_after, crate::Control::Change("Bob"), 400)
            .unwrap();
        assert_eq!(
            session.presentation_values(main).unwrap().own,
            &[Value::text("Bob")]
        );
    }

    /// UNIV-8373 P2 #1: Removing an authored constant or reactive binding from a
    /// paired element (`padding=24 opacity=0.5` -> removed) must recreate the
    /// object (`Create` + `MoveId`-rescue children + `Drop`) so stale values do
    /// not linger on the engine object while preserving paired children's IDs.
    #[test]
    fn adopt_recreates_paired_element_when_constant_or_binding_removed() {
        let src_v1 = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state dim = true
  view
    column id="root_col"
      column id="card" padding=24 opacity=0.5
        text "Keep Me" id="child_text"
      box id="bound_box" opacity=(dim ? 0.4 : 1.0)
"##;

        let src_v2 = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state dim = true
  view
    column id="root_col"
      column id="card"
        text "Keep Me" id="child_text"
      box id="bound_box"
"##;

        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");

        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open");
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let main = session.presented(0).unwrap().presentation;
        drain_round(&mut session, main);

        let old_card_id = live_id_by_authored(&session, &v1.names, main, "Main", "card");
        let child_id = live_id_by_authored(&session, &v1.names, main, "Main", "child_text");
        let old_bound_box_id = live_id_by_authored(&session, &v1.names, main, "Main", "bound_box");

        let pairs = pair_same_structure(&v1, &v2);
        let writes = session.adopt(v2.plan, &pairs).expect("adopt removed props");

        let new_card_id = live_id_by_authored(&session, &v2.names, main, "Main", "card");
        let new_bound_box_id = live_id_by_authored(&session, &v2.names, main, "Main", "bound_box");

        // Both `card` (constant removed) and `bound_box` (binding removed) were recreated!
        assert_ne!(new_card_id, old_card_id, "card with removed padding/opacity must be recreated");
        assert_ne!(new_bound_box_id, old_bound_box_id, "box with removed opacity binding must be recreated");
        assert!(writes.iter().any(|w| matches!(w, Write::Create { id, .. } if *id == new_card_id)));
        assert!(writes.iter().any(|w| matches!(w, Write::Drop { id, .. } if *id == old_card_id)));
        assert!(writes.iter().any(|w| matches!(w, Write::Create { id, .. } if *id == new_bound_box_id)));
        assert!(writes.iter().any(|w| matches!(w, Write::Drop { id, .. } if *id == old_bound_box_id)));

        // Paired child inside `card` survived with its exact live engine object ID,
        // moved into `new_card_id` BEFORE `Drop(old_card_id)`!
        assert_eq!(live_id_by_authored(&session, &v2.names, main, "Main", "child_text"), child_id);
        let move_pos = writes
            .iter()
            .position(|w| matches!(w, Write::MoveId { id, parent: ObjectRef::Id(p), .. } if *id == child_id && *p == new_card_id))
            .unwrap_or_else(|| panic!("expected MoveId rescuing child into new_card, got: {writes:#?}"));
        let drop_pos = writes
            .iter()
            .position(|w| matches!(w, Write::Drop { id, .. } if *id == old_card_id))
            .unwrap();
        assert!(move_pos < drop_pos);
    }

    /// UNIV-8373 P2 #2: An unpaired inline `if` arm with multiple top-level
    /// `ElementAt::Arm(_)` roots must drop EVERY root, and when its holder
    /// element is dropped/recreated (even if listed in `pairs`), its arm roots
    /// must NOT be double-dropped.
    #[test]
    fn adopt_unpaired_multi_root_if_arm_drops_all_roots_and_holder_drop_no_double_drop() {
        // Part A: Two unpaired showing inline `if` arms under a kept `holder` ->
        // every showing arm's `ElementAt::Arm(_)` root is dropped cleanly!
        let src_v1_two_arms = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state show_a = true
  state show_b = true
  view
    column id="holder" padding=12
      if show_a
        column id="arm_a"
          text "A1" id="a1"
          text "A2" id="a2"
      if show_b
        text "B1" id="arm_b"
"##;

        let src_v2_keep_holder = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state show_a = true
  state show_b = true
  view
    column id="holder" padding=12
      text "Replacement" id="rep"
"##;

        {
            let v1 = build_empty(src_v1_two_arms, "opened");
            let v2 = build_empty(src_v2_keep_holder, "opened");
            let (mut session, _) = Session::open(&v1.plan_bytes).expect("open");
            session.delivery().unwrap().online(true, 100).unwrap();
            session.delivery().unwrap().start("opened", 200).unwrap();
            let main = session.presented(0).unwrap().presentation;
            drain_round(&mut session, main);

            let main_comp = component_by_name(&v1.plan, "Main");
            let iv = session.device().alive.view.of(Instance(main.instance)).unwrap();
            let st = iv.state.as_ref().unwrap();
            let arm_a_base = st.made[0].expect("arm_a made base");
            let arm_b_base = st.made[1].expect("arm_b made base");
            let arm_id_of = |base: u64, name: &str| -> u64 {
                let obj = v1.names.object(main_comp, name).expect(name);
                let (el, pos) = v1.plan.made_object(main_comp, obj).expect("made");
                let (_, before) = v1.plan.element_place(el).expect("arm place");
                base + before + u64::from(pos)
            };
            let arm_a_id = arm_id_of(arm_a_base, "arm_a");
            let arm_b_id = arm_id_of(arm_b_base, "arm_b");

            let pairs = vec![(key_by_id(&v1, "Main", "holder"), key_by_id(&v2, "Main", "holder"))];
            let writes = session.adopt(v2.plan, &pairs).expect("adopt drop unpaired arms");
            let drops: Vec<u64> = writes
                .iter()
                .filter_map(|w| match w {
                    Write::Drop { id, .. } => Some(*id),
                    _ => None,
                })
                .collect();
            assert_eq!(drops, vec![arm_a_id, arm_b_id], "expected Drop for both unpaired arm roots: {drops:?}");
        }

        // Part B: holder in `pairs` but recreated (not kept because `opacity=0.5` on
        // the root LayoutNode was removed) -> only `holder` is dropped, NO double-drop
        // of the unpaired arm's root!
        let src_v1_holder = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state show = true
  view
    column id="holder" opacity=0.5
      if show
        text "Arm Child" id="arm_child"
"##;

        let src_v2_drop_holder = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state show = true
  view
    column id="holder"
      text "Replacement" id="rep"
"##;

        {
            let v1 = build_empty(src_v1_holder, "opened");
            let v2 = build_empty(src_v2_drop_holder, "opened");
            let (mut session, _) = Session::open(&v1.plan_bytes).expect("open");
            session.delivery().unwrap().online(true, 100).unwrap();
            session.delivery().unwrap().start("opened", 200).unwrap();
            let main = session.presented(0).unwrap().presentation;
            drain_round(&mut session, main);

            let holder_id = live_id_by_authored(&session, &v1.names, main, "Main", "holder");
            let main_comp = component_by_name(&v1.plan, "Main");
            let iv = session.device().alive.view.of(Instance(main.instance)).unwrap();
            let st = iv.state.as_ref().unwrap();
            let arm_base = st.made[0].expect("arm made base");
            let arm_obj = v1.names.object(main_comp, "arm_child").expect("arm_child");
            let (arm_el, arm_pos) = v1.plan.made_object(main_comp, arm_obj).expect("made");
            let (_, before) = v1.plan.element_place(arm_el).expect("arm place");
            let arm_child_id = arm_base + before + u64::from(arm_pos);

            let pairs = vec![(key_by_id(&v1, "Main", "holder"), key_by_id(&v2, "Main", "holder"))];
            let writes = session.adopt(v2.plan, &pairs).expect("adopt recreate holder");
            let drops: Vec<u64> = writes
                .iter()
                .filter_map(|w| match w {
                    Write::Drop { id, .. } => Some(*id),
                    _ => None,
                })
                .collect();
            assert_eq!(drops, vec![holder_id], "must drop only holder (no double-drop of arm root): {drops:?}");
            assert!(!drops.contains(&arm_child_id));
        }
    }

    /// UNIV-8373 P2 #3: Two `for` rows sharing a parentless `shared_def` object
    /// (compiled from `transition=... ease-out`) must pool that definition once
    /// per artboard owner, emit zero duplicate parentless `Create`s, and keep
    /// `IdRemap` strictly bijective across non-contiguous structural edits.
    #[test]
    fn adopt_pools_shared_defs_across_for_rows_with_bijective_id_remap() {
        let src_v1 = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state items = ["a", "b"]
  view
    column id="list"
      for item in items key=item
        RowItem(label=item)

component RowItem
  props
    label: string
  state active = false
  action toggle
    active = not active
  view
    column id="row_col"
      box id="pill" width=80 height=32 background-color=(active ? "#22C55E" : "#3B82F6") transition="background-color 200ms ease-out"
      button id="row_btn" press=toggle
        text `${label}` id="row_text"
"##;

        // v2: insert a new sibling `text "New"` inside RowItem -> forces non-contiguous
        // machine ID allocation and non-empty `IdRemap` across BOTH `for` rows!
        let src_v2 = r##"
routes nav
  main "/"

event client opened()

component App
  on opened
    open_main
  action open_main
    nav = push(nav, path("main"))
  view
    for e in stack(nav) key=e.id
      Main presentation="cover"

component Main
  state items = ["a", "b"]
  view
    column id="list"
      for item in items key=item
        RowItem(label=item)

component RowItem
  props
    label: string
  state active = false
  action toggle
    active = not active
  view
    column id="row_col"
      text "Badge" id="badge"
      box id="pill" width=80 height=32 background-color=(active ? "#22C55E" : "#3B82F6") transition="background-color 200ms ease-out"
      button id="row_btn" press=toggle
        text `${label}` id="row_text"
"##;

        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");

        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open");
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let main = session.presented(0).unwrap().presentation;
        drain_round(&mut session, main);

        // Confirm v1 actually compiled a parentless `shared_def` (interpolator) pooled on Main.
        let iv_before = session.device().alive.view.of(Instance(main.instance)).unwrap();
        assert!(
            !iv_before.state.as_ref().unwrap().shared_defs.is_empty(),
            "fixture must exercise pooled shared_defs"
        );
        assert_eq!(iv_before.nested.len(), 2, "two live for rows");

        let pairs = vec![
            (key_by_id(&v1, "Main", "list"), key_by_id(&v2, "Main", "list")),
            (key_by_id(&v1, "RowItem", "row_col"), key_by_id(&v2, "RowItem", "row_col")),
            (key_by_id(&v1, "RowItem", "pill"), key_by_id(&v2, "RowItem", "pill")),
            (key_by_id(&v1, "RowItem", "row_btn"), key_by_id(&v2, "RowItem", "row_btn")),
            (key_by_id(&v1, "RowItem", "row_text"), key_by_id(&v2, "RowItem", "row_text")),
        ];

        let row_comp = component_by_name(&v2.plan, "RowItem");
        let btn_obj = v2.names.object(row_comp, "row_btn").expect("row_btn");
        let (btn_el, btn_pos) = v2.plan.made_object(row_comp, btn_obj).expect("made");
        let btn_place = v2.plan.instance_place(btn_el).expect("place");

        let writes = session.adopt(v2.plan, &pairs).expect("adopt pooled for rows");
        let parentless_creates: Vec<u64> = writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, parent: None, .. } => Some(*id),
                _ => None,
            })
            .collect();
        assert!(
            parentless_creates.is_empty(),
            "paired shared_defs must be reused with zero duplicate parentless Creates, got: {parentless_creates:?}"
        );

        let remap = session
            .id_remaps
            .get(&main.instance)
            .expect("structural edit on RowItem must install non-empty IdRemap");
        assert!(remap.is_bijective(), "IdRemap must be strictly bijective: {remap:?}");
        drain_round(&mut session, main);

        // Both rows remain independently interactive after adoption!
        for row_idx in 0..2 {
            let iv = session.device().alive.view.of(Instance(main.instance)).unwrap();
            let base = iv.nested[row_idx].state.made_with.expect("row made_with");
            let m_id = base + btn_place + u64::from(btn_pos);
            let e_id = session.live_object_id(main, m_id);
            session
                .delivery()
                .unwrap()
                .scene_press(main, PressTarget::Created(e_id), &[], 300 + i64::try_from(row_idx).unwrap() * 10)
                .unwrap();
            assert_eq!(
                session.nested_values(main, row_idx).unwrap().own,
                &[Value::Bool(true)]
            );
        }
    }

    /// UNIV-8373 P2 #4:
    /// (A) After a structural `adopt()` that remaps a page's `hero` element ID,
    ///     a subsequent `presentation="move"` navigation translates all
    ///     `TAG_BEGIN_FLIGHTS` refs through `IdRemap` to live engine IDs.
    /// (B) Calling `adopt()` while a `surface_fade` or `leaving` row is active
    ///     refuses atomically without corrupting `session`, and once the
    ///     transition finishes, `adopt()` succeeds.
    #[test]
    fn adopt_remapped_page_translates_move_begin_flights_and_refuses_active_transitions() {
        let src_v1 = r##"
routes nav
  home "/"
  hero "/hero"
  faded "/faded"

event client opened()

component App
  on opened
    open_home
  action open_home
    nav = push(nav, path("home"))
  action go_hero
    nav = push(nav, path("hero"))
  action go_faded
    nav = push(nav, path("faded"))
  action go_back
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go_hero=go_hero, go_faded=go_faded) presentation="cover"
      if e.name == "hero"
        HeroPage(go_back=go_back) presentation="custom"
      if e.name == "faded"
        FadedPage(go_back=go_back) presentation="fade"

component Home
  props
    go_hero: action
    go_faded: action
  view
    column id="home_col" width=390 height=844
      box id="hero" shared-element="hero" width=120 height=120 background-color="#00cc66"
      button id="hero_btn" press=go_hero
        text "Hero"
      button id="faded_btn" press=go_faded
        text "Faded"

component HeroPage
  props
    go_back: action
  view
    column width=390 height=844
      box id="hero" shared-element="hero" width=320 height=320 background-color="#00cc66"
      button id="back_btn" press=go_back
        text "Back"

component FadedPage
  props
    go_back: action
  view
    column id="faded_col" width=390 height=844
      button id="back_btn" press=go_back
        text "Back"
"##;

        // v2: insert a new sibling BEFORE `hero` on `Home` so `hero`'s machine ID
        // diverges from its preserved live engine ID!
        let src_v2 = r##"
routes nav
  home "/"
  hero "/hero"
  faded "/faded"

event client opened()

component App
  on opened
    open_home
  action open_home
    nav = push(nav, path("home"))
  action go_hero
    nav = push(nav, path("hero"))
  action go_faded
    nav = push(nav, path("faded"))
  action go_back
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go_hero=go_hero, go_faded=go_faded) presentation="cover"
      if e.name == "hero"
        HeroPage(go_back=go_back) presentation="custom"
      if e.name == "faded"
        FadedPage(go_back=go_back) presentation="fade"

component Home
  props
    go_hero: action
    go_faded: action
  view
    column id="home_col" width=390 height=844
      text "Banner" id="banner"
      box id="hero" shared-element="hero" width=120 height=120 background-color="#00cc66"
      button id="hero_btn" press=go_hero
        text "Hero"
      button id="faded_btn" press=go_faded
        text "Faded"

component HeroPage
  props
    go_back: action
  view
    column width=390 height=844
      box id="hero" shared-element="hero" width=320 height=320 background-color="#00cc66"
      button id="back_btn" press=go_back
        text "Back"

component FadedPage
  props
    go_back: action
  view
    column id="faded_col" width=390 height=844
      button id="back_btn" press=go_back
        text "Back"
"##;

        let extract_begin_flight_refs = |ops: &[Operation]| -> Vec<[u64; 5]> {
            let mut flights = Vec::new();
            for op in ops {
                let Operation::Commands { buffer, .. } = op else { continue };
                if buffer.len() < 24 {
                    continue;
                }
                let mut offset = 24usize;
                while offset + 8 <= buffer.len() {
                    let tag = u16::from_le_bytes(buffer[offset..offset + 2].try_into().unwrap());
                    let len = u32::from_le_bytes(buffer[offset + 4..offset + 8].try_into().unwrap()) as usize;
                    if len < 8 || offset + len > buffer.len() {
                        break;
                    }
                    if tag == 13 && len >= 12 {
                        let count = u32::from_le_bytes(buffer[offset + 8..offset + 12].try_into().unwrap()) as usize;
                        let mut p = offset + 12;
                        for _ in 0..count {
                            if p + 84 > offset + len {
                                break;
                            }
                            let mut ids = [0u64; 5];
                            for (i, slot) in ids.iter_mut().enumerate() {
                                let rp = p + i * 12;
                                let kind = u32::from_le_bytes(buffer[rp..rp + 4].try_into().unwrap());
                                assert_eq!(kind, 2, "flight ref {i} must be Reference::Id");
                                *slot = u64::from_le_bytes(buffer[rp + 4..rp + 12].try_into().unwrap());
                            }
                            flights.push(ids);
                            p += 84;
                        }
                    }
                    offset += len;
                }
            }
            flights
        };

        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");
        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open");
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let home = session.presented(0).unwrap().presentation;
        drain_round(&mut session, home);

        // Part B1: Start a fade transition (`surface_fades` active) -> adopt must refuse atomically!
        let faded_btn_id = live_id_by_authored(&session, &v1.names, home, "Home", "faded_btn");
        session
            .delivery()
            .unwrap()
            .scene_press(home, PressTarget::Created(faded_btn_id), &[], 300)
            .unwrap();
        let faded = session.presented(1).unwrap().presentation;
        assert_eq!(session.write_phase(faded, Phase::Entering), Ok(true));
        let v2_tmp = build_empty(src_v2, "opened");
        let err = session
            .adopt(v2_tmp.plan, &[])
            .expect_err("must refuse adopt while surface_fade is active");
        assert!(matches!(err, AdoptRefused::IncompatibleSurface(_)), "got: {err:?}");

        // Session is completely untouched: complete fade & pop into `leaving`.
        drain_round(&mut session, home);
        assert_eq!(session.write_phase(faded, Phase::Idle), Ok(true));
        drain_round(&mut session, home);
        let faded_back = live_id_by_authored(&session, &v1.names, faded, "FadedPage", "back_btn");
        session
            .delivery()
            .unwrap()
            .scene_press(home, PressTarget::Created(faded_back), &[], 400)
            .unwrap();
        // Now `faded` is in `session.leaving` -> adopt must refuse atomically!
        let v2_tmp2 = build_empty(src_v2, "opened");
        let err = session
            .adopt(v2_tmp2.plan, &[])
            .expect_err("must refuse adopt while leaving row is active");
        assert!(matches!(err, AdoptRefused::IncompatibleSurface(_)), "got: {err:?}");

        // Finish leaving teardown so no transitions remain.
        assert_eq!(session.write_phase(faded, Phase::Exiting), Ok(true));
        session.left(faded).unwrap();
        drain_round(&mut session, home);

        // Part A: Now adopt v2 (adds `banner` before `hero` on `Home`), remapping `hero`!
        let hero_engine_id = live_id_by_authored(&session, &v1.names, home, "Home", "hero");
        let hero_btn_engine_id = live_id_by_authored(&session, &v1.names, home, "Home", "hero_btn");
        let home_comp_v2 = component_by_name(&v2.plan, "Home");
        let hero_obj_v2 = v2.names.object(home_comp_v2, "hero").expect("hero");
        let (hero_el_v2, hero_pos_v2) = v2.plan.made_object(home_comp_v2, hero_obj_v2).expect("made");
        let hero_place_v2 = v2.plan.instance_place(hero_el_v2).unwrap();
        let pairs = vec![
            (key_by_id(&v1, "Home", "home_col"), key_by_id(&v2, "Home", "home_col")),
            (key_by_id(&v1, "Home", "hero"), key_by_id(&v2, "Home", "hero")),
            (key_by_id(&v1, "Home", "hero_btn"), key_by_id(&v2, "Home", "hero_btn")),
            (key_by_id(&v1, "Home", "faded_btn"), key_by_id(&v2, "Home", "faded_btn")),
        ];
        session.adopt(v2.plan, &pairs).expect("adopt once idle");
        drain_round(&mut session, home);

        // Confirm `hero` kept its live engine ID while its machine ID changed!
        let home_base = session
            .device()
            .alive
            .view
            .of(Instance(home.instance))
            .unwrap()
            .state
            .as_ref()
            .unwrap()
            .made_with
            .unwrap();
        let hero_machine_id = home_base + hero_place_v2 + u64::from(hero_pos_v2);
        assert_ne!(hero_machine_id, hero_engine_id, "hero must be remapped");
        assert_eq!(session.live_object_id(home, hero_machine_id), hero_engine_id);

        // Navigate to `HeroPage` (`presentation="move"`) and trigger `BeginFlights`.
        session
            .delivery()
            .unwrap()
            .scene_press(home, PressTarget::Created(hero_btn_engine_id), &[], 500)
            .unwrap();
        let hero_pres = session.presented(1).unwrap().presentation;
        let top_route = session.top_route().map(|(n, id)| (n.to_owned(), id));
        let hero_comp_v2 = component_by_name(session.plan(), "HeroPage");
        let hero_steps = session
            .plan
            .transition(hero_comp_v2)
            .map(|c| c.timing);
        let env_rm = session.environment().reduce_motion;
        assert_eq!(session.write_phase(hero_pres, Phase::Entering), Ok(true));
        let step_info = format!("{:?}", session.row_step(hero_pres));
        let ops = drain_round(&mut session, home);
        let flights = extract_begin_flight_refs(&ops);
        assert!(
            !flights.is_empty(),
            "expected TAG_BEGIN_FLIGHTS in move round ops; top_route={top_route:?}, home_comp_v2={home_comp_v2:?}, hero_comp_v2={hero_comp_v2:?}, hero_steps={hero_steps:?}, env_rm={env_rm}, row_step={step_info}, ops_len={}",
            ops.len()
        );
        // Every flight references `hero_engine_id` (NEVER the raw remapped `hero_machine_id`)!
        assert!(
            flights.iter().any(|refs| refs[1..5].contains(&hero_engine_id)),
            "expected BeginFlights to reference live engine id {hero_engine_id}, got: {flights:?}"
        );
        assert!(
            !flights.iter().any(|refs| refs[1..5].contains(&hero_machine_id)),
            "BeginFlights must NOT leak raw machine id {hero_machine_id}, got: {flights:?}"
        );
    }

    #[derive(Debug, Clone, PartialEq)]
    enum DecodedOp {
        Create { id: u64, kind: u16, parent: Option<u64> },
        Move { id: u64, parent: Option<u64> },
        Drop { id: u64 },
        SetText { id: u64, property: u16, text: String },
        SetOther { id: u64, property: u16 },
    }

    /// Decode `Operation::Commands` (NXCB v1) and `Operation::SetCreated` into a
    /// flat chronological sequence for verifying causal ordering (`Create`/`Move`
    /// before `Drop`) and exact engine-space IDs produced by `adopt_component_view`.
    fn decode_operations(ops: &[Operation]) -> Vec<DecodedOp> {
        const HEADER_LEN: usize = 24;
        const REF_ID: u32 = 2;
        let read_ref = |buf: &[u8], pos: usize| -> Option<u64> {
            let kind = u32::from_le_bytes(buf[pos..pos + 4].try_into().unwrap());
            (kind == REF_ID).then(|| u64::from_le_bytes(buf[pos + 4..pos + 12].try_into().unwrap()))
        };
        let mut out = Vec::new();
        for op in ops {
            match op {
                Operation::Commands { buffer, .. } => {
                    assert_eq!(&buffer[0..4], b"NXCB");
                    let total = u64::from_le_bytes(buffer[8..16].try_into().unwrap()) as usize;
                    let mut off = HEADER_LEN;
                    while off < total {
                        let tag = u16::from_le_bytes(buffer[off..off + 2].try_into().unwrap());
                        let len = u32::from_le_bytes(buffer[off + 4..off + 8].try_into().unwrap()) as usize;
                        match tag {
                            1 => {
                                // TAG_CREATE: id(8)@+8, kind(2)@+16, parent(12)@+20
                                let id = u64::from_le_bytes(buffer[off + 8..off + 16].try_into().unwrap());
                                let kind = u16::from_le_bytes(buffer[off + 16..off + 18].try_into().unwrap());
                                let parent = read_ref(buffer, off + 20);
                                out.push(DecodedOp::Create { id, kind, parent });
                            }
                            2 => {
                                // TAG_SET: object(12)@+8, prop(2)@+20, kind(1)@+22, val@+24
                                if let Some(id) = read_ref(buffer, off + 8) {
                                    let property = u16::from_le_bytes(buffer[off + 20..off + 22].try_into().unwrap());
                                    let val_kind = buffer[off + 22];
                                    if val_kind == 5 {
                                        // VALUE_KIND_TEXT: len(4)@+24, bytes@+28
                                        let slen = u32::from_le_bytes(buffer[off + 24..off + 28].try_into().unwrap()) as usize;
                                        let text = String::from_utf8_lossy(&buffer[off + 28..off + 28 + slen]).into_owned();
                                        out.push(DecodedOp::SetText { id, property, text });
                                    } else {
                                        out.push(DecodedOp::SetOther { id, property });
                                    }
                                }
                            }
                            3 => {
                                // TAG_DROP: element(12)@+8
                                if let Some(id) = read_ref(buffer, off + 8) {
                                    out.push(DecodedOp::Drop { id });
                                }
                            }
                            4 => {
                                // TAG_MOVE: id(12)@+8, parent(12)@+20
                                if let Some(id) = read_ref(buffer, off + 8) {
                                    let parent = read_ref(buffer, off + 20);
                                    out.push(DecodedOp::Move { id, parent });
                                }
                            }
                            _ => {}
                        }
                        off += len;
                    }
                }
                Operation::SetCreated { id, property, value, .. } => match value {
                    primer_plan::property::Written::Text(text) => out.push(DecodedOp::SetText {
                        id: *id,
                        property: *property,
                        text: text.clone(),
                    }),
                    _ => out.push(DecodedOp::SetOther {
                        id: *id,
                        property: *property,
                    }),
                },
                _ => {}
            }
        }
        out
    }

    /// Engine object IDs for every sub-object `0..object_count` of an authored element
    /// in a standalone `(ComponentView, IdRemap)`.
    fn component_view_element_engine_ids(
        built: &Built,
        comp_name: &str,
        elem_id: &str,
        view: &nux_machine::ComponentView,
        remap: &crate::IdRemap,
    ) -> Vec<u64> {
        let comp = component_by_name(&built.plan, comp_name);
        let obj = built
            .names
            .object(comp, elem_id)
            .unwrap_or_else(|| panic!("object `{elem_id}` missing in `{comp_name}`"));
        let (el, _pos) = built.plan.made_object(comp, obj).expect("made object");
        let t = built.plan.tables();
        let (base, before) = if let Some(before) = built.plan.instance_place(el) {
            (view.made_with.expect("made_with"), before)
        } else {
            let (arm, before) = built.plan.element_place(el).expect("element place");
            let reg = t.arms[arm.index()].region;
            let comp_row = &t.components[comp.index()];
            let k = (reg.0 - comp_row.regions.start) as usize;
            (view.made[k].expect("made[k]"), before)
        };
        let count = t.element_objects_of(el).unwrap().len();
        (0..count)
            .map(|off| remap.to_engine(base + before + off as u64))
            .collect()
    }

    #[test]
    fn adopt_component_view_add_delete_reorder_wrap_unwrap_and_non_contiguous_remap() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let wrap_root = |body: &str| {
            format!(
                r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

{body}
"##
            )
        };

        let src_v1 = wrap_root(
            r##"
component Card
  view
    column id="root_col"
      text "Alpha" id="a"
      text "Beta" id="b"
      text "Gamma" id="c"
"##,
        );
        // v2: delete B, add D, reorder C before A -> [C, D, A]
        let src_v2 = wrap_root(
            r##"
component Card
  view
    column id="root_col"
      text "Gamma" id="c"
      text "Delta" id="d"
      text "Alpha" id="a"
"##,
        );
        // v3: wrap A inside a new column wrapper `wrap`
        let src_v3 = wrap_root(
            r##"
component Card
  view
    column id="root_col"
      text "Gamma" id="c"
      text "Delta" id="d"
      column id="wrap"
        text "Alpha" id="a"
"##,
        );
        // v4: unwrap A back out of `wrap` (drop `wrap` after rescuing A!)
        let src_v4 = wrap_root(
            r##"
component Card
  view
    column id="root_col"
      text "Gamma" id="c"
      text "Delta" id="d"
      text "Alpha" id="a"
"##,
        );

        let v1 = build_empty(&src_v1, "opened");
        let v2 = build_empty(&src_v2, "opened");
        let v3 = build_empty(&src_v3, "opened");
        let v4 = build_empty(&src_v4, "opened");

        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_v1 = component_by_name(&v1.plan, "Card");
        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card_v1, &[], &[], env.clone(), place).expect("v1 view");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "add_delete_reorder init");
        let init_next_id = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let remap1 = IdRemap::identity();

        let root_ids_1 = component_view_element_engine_ids(&v1, "Card", "root_col", &view1, &remap1);
        let a_ids_1 = component_view_element_engine_ids(&v1, "Card", "a", &view1, &remap1);
        let b_ids_1 = component_view_element_engine_ids(&v1, "Card", "b", &view1, &remap1);
        let c_ids_1 = component_view_element_engine_ids(&v1, "Card", "c", &view1, &remap1);

        // Round 1: v1 -> v2 (delete B, add D, reorder C before A).
        let pairs_12 = vec![
            (key_by_id(&v1, "Card", "root_col"), key_by_id(&v2, "Card", "root_col")),
            (key_by_id(&v1, "Card", "a"), key_by_id(&v2, "Card", "a")),
            (key_by_id(&v1, "Card", "c"), key_by_id(&v2, "Card", "c")),
        ];
        let card_v2 = component_by_name(&v2.plan, "Card");
        let adopted2 = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card_v1,
            card_v2,
            &view1,
            &nested1,
            &remap1,
            init_next_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &pairs_12,
        )
        .expect("adopt v1->v2");
        apply_ops_to_live_scene(&mut live_scene, &adopted2.operations, "add_delete_reorder v1->v2");

        assert!(adopted2.remap.is_bijective(), "v2 remap must be bijective");
        assert!(!adopted2.remap.is_empty(), "reorder+add+delete must produce non-empty remap");
        assert_eq!(component_view_element_engine_ids(&v2, "Card", "root_col", &adopted2.view, &adopted2.remap), root_ids_1);
        assert_eq!(component_view_element_engine_ids(&v2, "Card", "a", &adopted2.view, &adopted2.remap), a_ids_1);
        assert_eq!(component_view_element_engine_ids(&v2, "Card", "c", &adopted2.view, &adopted2.remap), c_ids_1);
        let d_ids_2 = component_view_element_engine_ids(&v2, "Card", "d", &adopted2.view, &adopted2.remap);
        assert!(d_ids_2.iter().all(|&id| id >= init_next_id && id < adopted2.next_engine_id));
        assert_eq!(live_scene_box_children(&live_scene, root_ids_1[0]), vec![c_ids_1[0], d_ids_2[0], a_ids_1[0]]);

        let ops2 = decode_operations(&adopted2.operations);
        assert!(ops2.iter().any(|op| matches!(op, DecodedOp::Create { id, .. } if *id == d_ids_2[0])));
        assert!(ops2.iter().any(|op| matches!(op, DecodedOp::Drop { id } if *id == b_ids_1[0])));
        assert!(ops2.iter().any(|op| matches!(op, DecodedOp::Move { id, .. } if *id == a_ids_1[0] || *id == c_ids_1[0])));

        // Round 2: v2 -> v3 (wrap A inside new column `wrap`).
        let pairs_23 = vec![
            (key_by_id(&v2, "Card", "root_col"), key_by_id(&v3, "Card", "root_col")),
            (key_by_id(&v2, "Card", "c"), key_by_id(&v3, "Card", "c")),
            (key_by_id(&v2, "Card", "d"), key_by_id(&v3, "Card", "d")),
            (key_by_id(&v2, "Card", "a"), key_by_id(&v3, "Card", "a")),
        ];
        let card_v3 = component_by_name(&v3.plan, "Card");
        let adopted3 = adopt_component_view(
            &v2.plan,
            &v3.plan,
            card_v2,
            card_v3,
            &adopted2.view,
            &adopted2.nested,
            &adopted2.remap,
            adopted2.next_engine_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &pairs_23,
        )
        .expect("adopt v2->v3 wrap");
        apply_ops_to_live_scene(&mut live_scene, &adopted3.operations, "add_delete_reorder v2->v3 wrap");

        assert!(adopted3.remap.is_bijective());
        assert_eq!(component_view_element_engine_ids(&v3, "Card", "a", &adopted3.view, &adopted3.remap), a_ids_1);
        let wrap_ids_3 = component_view_element_engine_ids(&v3, "Card", "wrap", &adopted3.view, &adopted3.remap);
        assert_eq!(live_scene_box_children(&live_scene, root_ids_1[0]), vec![c_ids_1[0], d_ids_2[0], wrap_ids_3[0]]);
        assert_eq!(live_scene_box_children(&live_scene, wrap_ids_3[0]), vec![a_ids_1[0]]);
        let ops3 = decode_operations(&adopted3.operations);
        let create_wrap_pos = ops3
            .iter()
            .position(|op| matches!(op, DecodedOp::Create { id, .. } if *id == wrap_ids_3[0]))
            .expect("wrap Create");
        let move_a_into_wrap_pos = ops3
            .iter()
            .position(|op| matches!(op, DecodedOp::Move { id, parent: Some(p) } if *id == a_ids_1[0] && *p == wrap_ids_3[0]))
            .expect("Move A into wrap");
        assert!(create_wrap_pos < move_a_into_wrap_pos, "wrap must be Created before A is Moved into it");

        // Round 3: v3 -> v4 (unwrap A out of `wrap` and drop `wrap`).
        let pairs_34 = vec![
            (key_by_id(&v3, "Card", "root_col"), key_by_id(&v4, "Card", "root_col")),
            (key_by_id(&v3, "Card", "c"), key_by_id(&v4, "Card", "c")),
            (key_by_id(&v3, "Card", "d"), key_by_id(&v4, "Card", "d")),
            (key_by_id(&v3, "Card", "a"), key_by_id(&v4, "Card", "a")),
        ];
        let card_v4 = component_by_name(&v4.plan, "Card");
        let adopted4 = adopt_component_view(
            &v3.plan,
            &v4.plan,
            card_v3,
            card_v4,
            &adopted3.view,
            &adopted3.nested,
            &adopted3.remap,
            adopted3.next_engine_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs_34,
        )
        .expect("adopt v3->v4 unwrap");
        apply_ops_to_live_scene(&mut live_scene, &adopted4.operations, "add_delete_reorder v3->v4 unwrap");
        assert_eq!(live_scene_box_children(&live_scene, root_ids_1[0]), vec![c_ids_1[0], d_ids_2[0], a_ids_1[0]]);

        assert!(adopted4.remap.is_bijective());
        assert_eq!(component_view_element_engine_ids(&v4, "Card", "a", &adopted4.view, &adopted4.remap), a_ids_1);
        assert_eq!(component_view_element_engine_ids(&v4, "Card", "c", &adopted4.view, &adopted4.remap), c_ids_1);
        assert_eq!(component_view_element_engine_ids(&v4, "Card", "d", &adopted4.view, &adopted4.remap), d_ids_2);
        let ops4 = decode_operations(&adopted4.operations);
        let rescue_a_pos = ops4
            .iter()
            .position(|op| matches!(op, DecodedOp::Move { id, parent: Some(p) } if *id == a_ids_1[0] && *p == root_ids_1[0]))
            .expect("Move rescuing A back to root");
        let drop_wrap_pos = ops4
            .iter()
            .position(|op| matches!(op, DecodedOp::Drop { id } if *id == wrap_ids_3[0]))
            .expect("Drop wrap");
        assert!(rescue_a_pos < drop_wrap_pos, "A must be rescued by Move BEFORE wrap is Dropped");
    }

    fn apply_ops_to_live_scene(scene: &mut nux_engine::Scene, ops: &[Operation], label: &str) {
        for (idx, op) in ops.iter().enumerate() {
            match op {
                Operation::Commands { buffer, .. } => {
                    scene.apply_command_buffer(buffer).unwrap_or_else(|err| {
                        panic!("{label}: batch #{idx} rejected by live nux_engine::Scene::validate_stream: {err:?}")
                    });
                }
                Operation::SetCreated { id, property, value, .. } => {
                    let mut b = nux_engine::NxcbBuilder::new();
                    let target = nux_engine::ObjectRef::Id(*id);
                    match value {
                        primer_plan::property::Written::Number(v) => {
                            b.set_number(target, *property, *v);
                        }
                        primer_plan::property::Written::Unsigned(v) => {
                            b.set_unsigned(target, *property, *v);
                        }
                        primer_plan::property::Written::Bool(v) => {
                            b.set_bool(target, *property, *v);
                        }
                        primer_plan::property::Written::Color(v) => {
                            b.set_color(target, *property, *v);
                        }
                        primer_plan::property::Written::Text(s) => {
                            b.set_text(target, *property, s);
                        }
                    }
                    scene.apply_command_buffer(&b.finish()).unwrap_or_else(|err| {
                        panic!("{label}: SetCreated #{idx} rejected by live nux_engine::Scene::validate_stream: {err:?}")
                    });
                }
                _ => {}
            }
        }
        scene.advance(0.0);
    }

    fn live_scene_box_children(scene: &nux_engine::Scene, parent_id: u64) -> Vec<u64> {
        let Some(p_idx) = scene.resolve_ref(nux_engine::ObjectRef::Id(parent_id)) else {
            return Vec::new();
        };
        scene
            .node_children(p_idx.0)
            .into_iter()
            .filter_map(|slot| {
                let cid = scene.node_command_id(slot)?;
                (scene.tree.kind(nux_engine::NodeIdx(slot)) == nux_engine::tree::NodeKind::Box).then_some(cid)
            })
            .collect()
    }

    #[test]
    fn adopt_component_view_property_removal_emits_create_and_move_before_drop_with_non_contiguous_sub_objects() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let src_v1 = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  view
    column id="root_col"
      column id="card" padding=24 opacity=0.5
        text "Child" id="child"
      column id="style_only" padding=12
        text "Keep" id="keep"
      box id="attach_box" width=40 height=20
"##;
        // `card` removes root `opacity=0.5` AND style `padding=24` -> whole `card` recreated, `child` rescued via MoveId before Drop!
        // `style_only` removes ONLY `padding=12` (on non-droppable LayoutCssStyle) -> owning box cleanly recreated, `keep` rescued via MoveId before Drop (zero `ParentNotNew` / `DropNotLayoutBox`)!
        // `attach_box` keeps its root box ID while attaching a new `BoxFilter` (`filter="blur(4px)"`) -> non-contiguous sub-object IDs translated cleanly by `remap.to_engine`!
        let src_v2 = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  view
    column id="root_col"
      column id="card"
        text "Child" id="child"
      column id="style_only"
        text "Keep" id="keep"
      box id="attach_box" width=40 height=20 filter="blur(4px)"
"##;

        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_v1 = component_by_name(&v1.plan, "Card");
        let card_v2 = component_by_name(&v2.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card_v1, &[], &[], env.clone(), place).expect("v1 view");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "property_removal init");

        let next_id = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let remap1 = IdRemap::identity();

        let old_card_ids = component_view_element_engine_ids(&v1, "Card", "card", &view1, &remap1);
        let old_child_ids = component_view_element_engine_ids(&v1, "Card", "child", &view1, &remap1);
        let old_style_only_ids = component_view_element_engine_ids(&v1, "Card", "style_only", &view1, &remap1);
        let old_keep_ids = component_view_element_engine_ids(&v1, "Card", "keep", &view1, &remap1);
        let old_attach_ids = component_view_element_engine_ids(&v1, "Card", "attach_box", &view1, &remap1);

        let old_style_slot = live_scene.resolve_ref(nux_engine::ObjectRef::Id(old_style_only_ids[0])).unwrap();
        assert_eq!(live_scene.node_solved_padding(old_style_slot.0), Some([12.0, 12.0, 12.0, 12.0]));

        let pairs = pair_same_structure(&v1, &v2);
        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card_v1,
            card_v2,
            &view1,
            &nested1,
            &remap1,
            next_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs,
        )
        .expect("adopt property removal");

        apply_ops_to_live_scene(&mut live_scene, &adopted.operations, "property_removal adopt");

        assert!(adopted.remap.is_bijective());
        let new_card_ids = component_view_element_engine_ids(&v2, "Card", "card", &adopted.view, &adopted.remap);
        let new_child_ids = component_view_element_engine_ids(&v2, "Card", "child", &adopted.view, &adopted.remap);
        let new_style_only_ids = component_view_element_engine_ids(&v2, "Card", "style_only", &adopted.view, &adopted.remap);
        let new_keep_ids = component_view_element_engine_ids(&v2, "Card", "keep", &adopted.view, &adopted.remap);
        let new_attach_ids = component_view_element_engine_ids(&v2, "Card", "attach_box", &adopted.view, &adopted.remap);

        // Both `card` and `style_only` cleanly recreated their owning layout boxes while rescuing children!
        assert_ne!(new_card_ids[0], old_card_ids[0], "card root with removed opacity must be recreated");
        assert_eq!(new_child_ids, old_child_ids, "paired child inside card must preserve all IDs");
        assert_ne!(
            new_style_only_ids[0], old_style_only_ids[0],
            "style_only with removed LayoutCssStyle padding must recreate owning box (zero ParentNotNew/DropNotLayoutBox)"
        );
        assert_eq!(new_keep_ids, old_keep_ids, "paired child `keep` inside recreated `style_only` must be rescued");
        let new_style_slot = live_scene.resolve_ref(nux_engine::ObjectRef::Id(new_style_only_ids[0])).unwrap();
        assert_eq!(
            live_scene.node_solved_padding(new_style_slot.0),
            Some([0.0, 0.0, 0.0, 0.0]),
            "recreated style_only must have padding cleared in live Scene"
        );
        assert_eq!(live_scene_box_children(&live_scene, new_style_only_ids[0]), vec![old_keep_ids[0]]);

        // `attach_box` kept its root box ID while attaching a `BoxFilter` sub-object ->
        // its sub-object IDs are non-contiguous and cleanly translated by `remap.to_engine`!
        assert_eq!(new_attach_ids[0], old_attach_ids[0], "attach_box keeps live root box ID");
        assert!(new_attach_ids.len() > old_attach_ids.len());
        let max_attach_id = new_attach_ids.iter().copied().max().unwrap();
        assert!(
            max_attach_id >= new_attach_ids[0] + (new_attach_ids.len() as u64),
            "attached sub-object must have non-contiguous engine ID: {new_attach_ids:?}"
        );
        assert!(
            new_attach_ids
                .iter()
                .enumerate()
                .any(|(i, &id)| id != new_attach_ids[0] + i as u64),
            "attached sub-object IDs must be non-contiguous: {new_attach_ids:?}"
        );

        let ops = decode_operations(&adopted.operations);
        let create_new_card = ops
            .iter()
            .position(|op| matches!(op, DecodedOp::Create { id, .. } if *id == new_card_ids[0]))
            .expect("Create new card");
        let move_child = ops
            .iter()
            .position(|op| matches!(op, DecodedOp::Move { id, parent: Some(p) } if *id == old_child_ids[0] && *p == new_card_ids[0]))
            .expect("Move child into new card");
        let drop_old_card = ops
            .iter()
            .position(|op| matches!(op, DecodedOp::Drop { id } if *id == old_card_ids[0]))
            .expect("Drop old card");
        assert!(create_new_card < move_child, "Create new card must precede Move child");
        assert!(move_child < drop_old_card, "Move child must precede Drop old card");

        let create_new_style_box = ops
            .iter()
            .position(|op| matches!(op, DecodedOp::Create { id, .. } if *id == new_style_only_ids[0]))
            .expect("Create new style_only box");
        let move_keep = ops
            .iter()
            .position(|op| matches!(op, DecodedOp::Move { id, parent: Some(p) } if *id == old_keep_ids[0] && *p == new_style_only_ids[0]))
            .expect("Move keep into new style_only box");
        let drop_old_style_box = ops
            .iter()
            .position(|op| matches!(op, DecodedOp::Drop { id } if *id == old_style_only_ids[0]))
            .expect("Drop old style_only box");
        assert!(create_new_style_box < move_keep);
        assert!(move_keep < drop_old_style_box);
    }

    #[test]
    fn adopt_component_view_reevaluate_at_rest_vs_preserve_live_and_invalid_overrides() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let header = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card(subtitle="Sub0") presentation="cover"
"##;

        let src_v1 = format!(
            r##"{header}
component Badge
  props
    prefix: string
  state tag = "ChildOld"
  state derived = `${{prefix}}!`
  view
    column id="badge_col"
      text `${{tag}}` id="badge_tag"
      text `${{derived}}` id="badge_derived"

component Card
  props
    subtitle: string
  state title = "Old"
  state badge = "Initial"
  state count = 1
  view
    column id="root_col"
      text `${{title}}` id="title_txt"
      text `${{badge}}` id="badge_txt"
      text `${{subtitle}}` id="sub_txt"
      Badge(prefix=title)
"##
        );

        // v2: edit `title` initializer `"Old"` -> `"New"`, edit `badge` initializer
        // `"Initial"` -> `"EditedDefault"`, change `count` type `number` -> `text`,
        // and edit nested `Badge`'s `tag` initializer `"ChildOld"` -> `"ChildNew"`.
        let src_v2 = format!(
            r##"{header}
component Badge
  props
    prefix: string
  state tag = "ChildNew"
  state derived = `${{prefix}}!`
  view
    column id="badge_col"
      text `${{tag}}` id="badge_tag"
      text `${{derived}}` id="badge_derived"

component Card
  props
    subtitle: string
  state title = "New"
  state badge = "EditedDefault"
  state count = "now-text"
  view
    column id="root_col"
      text `${{title}}` id="title_txt"
      text `${{badge}}` id="badge_txt"
      text `${{subtitle}}` id="sub_txt"
      Badge(prefix=title)
"##
        );

        // v2_compat: same slot types as v1 (only `title` and `Badge.tag` initializers edited)
        // to contrast `PreserveLive` vs `ReevaluateAtRest`.
        let src_v2_compat = format!(
            r##"{header}
component Badge
  props
    prefix: string
  state tag = "ChildNew"
  state derived = `${{prefix}}!`
  view
    column id="badge_col"
      text `${{tag}}` id="badge_tag"
      text `${{derived}}` id="badge_derived"

component Card
  props
    subtitle: string
  state title = "New"
  state badge = "EditedDefault"
  state count = 1
  view
    column id="root_col"
      text `${{title}}` id="title_txt"
      text `${{badge}}` id="badge_txt"
      text `${{subtitle}}` id="sub_txt"
      Badge(prefix=title)
"##
        );

        let v1 = build_empty(&src_v1, "opened");
        let v2 = build_empty(&src_v2, "opened");
        let v2_compat = build_empty(&src_v2_compat, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_v1 = component_by_name(&v1.plan, "Card");
        let card_v2 = component_by_name(&v2.plan, "Card");
        let card_v2c = component_by_name(&v2_compat.plan, "Card");

        let (view1, nested1, init_writes) = nux_machine::component_view(
            &v1.plan,
            card_v1,
            &[(0, Value::Text("Sub1".to_owned()))],
            &[(1, Value::Text("PinnedBadge".to_owned()))],
            env.clone(),
            place,
        )
        .expect("v1 view");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene_rest = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene_rest, &init_ops, "reevaluate_at_rest init");
        let mut live_scene_live = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene_live, &init_ops, "preserve_live init");
        let next_id = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let remap1 = IdRemap::identity();
        let title_ids_1 = component_view_element_engine_ids(&v1, "Card", "title_txt", &view1, &remap1);
        let badge_ids_1 = component_view_element_engine_ids(&v1, "Card", "badge_txt", &view1, &remap1);
        let sub_ids_1 = component_view_element_engine_ids(&v1, "Card", "sub_txt", &view1, &remap1);

        // 1. ReevaluateAtRest:
        //    - `title` (slot 0, not overridden) reevaluates `"Old"` -> `"New"`
        //    - `badge` (slot 1, explicitly in `overridden_own`) stays `"PinnedBadge"`
        //    - `count` (slot 2, stale `Number(99)` override no longer fits `text`) drops invalid override and evaluates `"now-text"`!
        //    - `subtitle` (prop 0) updates `"Sub1"` -> `"Sub2"`
        //    - nested `Badge` reevaluates `tag` -> `"ChildNew"` AND `derived` -> `"New!"`!
        let pairs_12 = pair_same_structure(&v1, &v2);
        let overridden_own = [
            (1u32, Value::Text("PinnedBadge".to_owned())),
            (2u32, Value::Number(Number::saturate(99.0))),
            (99u32, Value::Bool(true)), // out-of-range override must also be dropped cleanly
        ];
        let adopted_rest = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card_v1,
            card_v2,
            &view1,
            &nested1,
            &remap1,
            next_id,
            &[(0, Value::Text("Sub2".to_owned()))],
            SlotAdoptionPolicy::ReevaluateAtRest {
                overridden_own: &overridden_own,
            },
            env.clone(),
            place,
            &pairs_12,
        )
        .expect("ReevaluateAtRest adopt");
        apply_ops_to_live_scene(&mut live_scene_rest, &adopted_rest.operations, "reevaluate_at_rest adopt");
        assert_eq!(
            live_scene_rest.collect_subtree_text(0),
            vec!["New", "PinnedBadge", "Sub2", "ChildNew", "New!"]
        );

        assert_eq!(adopted_rest.view.slots[0], Value::Text("New".to_owned()));
        assert_eq!(adopted_rest.view.slots[1], Value::Text("PinnedBadge".to_owned()));
        assert_eq!(adopted_rest.view.slots[2], Value::Text("now-text".to_owned()));
        assert_eq!(adopted_rest.view.props[0], Value::Text("Sub2".to_owned()));
        assert_eq!(adopted_rest.nested.len(), 1);
        assert_eq!(adopted_rest.nested[0].state.props[0], Value::Text("New".to_owned()));
        assert_eq!(adopted_rest.nested[0].state.slots[0], Value::Text("ChildNew".to_owned()));
        assert_eq!(adopted_rest.nested[0].state.slots[1], Value::Text("New!".to_owned()));

        // Paired elements preserved exact live engine IDs and emitted text updates in-place!
        assert_eq!(
            component_view_element_engine_ids(&v2, "Card", "title_txt", &adopted_rest.view, &adopted_rest.remap),
            title_ids_1
        );
        assert_eq!(
            component_view_element_engine_ids(&v2, "Card", "badge_txt", &adopted_rest.view, &adopted_rest.remap),
            badge_ids_1
        );
        assert_eq!(
            component_view_element_engine_ids(&v2, "Card", "sub_txt", &adopted_rest.view, &adopted_rest.remap),
            sub_ids_1
        );
        let ops_rest = decode_operations(&adopted_rest.operations);
        assert!(!ops_rest.iter().any(|op| matches!(op, DecodedOp::Create { .. } | DecodedOp::Drop { .. })));
        let set_texts: Vec<&str> = ops_rest
            .iter()
            .filter_map(|op| match op {
                DecodedOp::SetText { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(set_texts.contains(&"New"), "expected SetText `New`, got {set_texts:?}");
        assert!(set_texts.contains(&"Sub2"), "expected SetText `Sub2`, got {set_texts:?}");
        assert!(set_texts.contains(&"ChildNew"), "expected nested SetText `ChildNew`, got {set_texts:?}");
        assert!(set_texts.contains(&"New!"), "expected nested derived SetText `New!`, got {set_texts:?}");
        assert!(!set_texts.contains(&"PinnedBadge"), "unchanged overridden badge must not emit redundant write");

        // 2. PreserveLive on compatible v2_compat keeps live values (`"Old"`, `"PinnedBadge"`, `"ChildOld"`, `"Sub1"`)!
        let pairs_12c = pair_same_structure(&v1, &v2_compat);
        let adopted_live = adopt_component_view(
            &v1.plan,
            &v2_compat.plan,
            card_v1,
            card_v2c,
            &view1,
            &nested1,
            &remap1,
            next_id,
            &[],
            SlotAdoptionPolicy::PreserveLive,
            env,
            place,
            &pairs_12c,
        )
        .expect("PreserveLive adopt");
        apply_ops_to_live_scene(&mut live_scene_live, &adopted_live.operations, "preserve_live adopt");
        assert_eq!(
            live_scene_live.collect_subtree_text(0),
            vec!["Old", "PinnedBadge", "Sub1", "ChildOld", "Old!"]
        );

        assert_eq!(adopted_live.view.slots[0], Value::Text("Old".to_owned()));
        assert_eq!(adopted_live.view.slots[1], Value::Text("PinnedBadge".to_owned()));
        assert_eq!(adopted_live.view.props[0], Value::Text("Sub1".to_owned()));
        assert_eq!(adopted_live.nested[0].state.slots[0], Value::Text("ChildOld".to_owned()));
        assert_eq!(adopted_live.nested[0].state.slots[1], Value::Text("Old!".to_owned()));
    }

    #[test]
    fn adopt_component_view_refuses_atomically_on_malformed_or_incompatible_inputs() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let src_v1 = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state title = "Old"
  view
    column id="root_col"
      text `${title}` id="label"
"##;
        let src_other = r##"
routes nav
  other "/"

event client opened()

component App
  on opened
    open_other
  action open_other
    nav = push(nav, path("other"))
  view
    for e in stack(nav) key=e.id
      Other presentation="cover"

component Other
  state title = "Old"
  view
    column id="root_col"
      text `${title}` id="label"
"##;
        let src_type_changed = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state title = 42
  view
    column id="root_col"
      text `${title}` id="label"
"##;

        let v1 = build_empty(src_v1, "opened");
        let other = build_empty(src_other, "opened");
        let changed = build_empty(src_type_changed, "opened");

        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_v1 = component_by_name(&v1.plan, "Card");
        let other_comp = component_by_name(&other.plan, "Other");
        let card_changed = component_by_name(&changed.plan, "Card");

        let (view1, nested1, _) =
            nux_machine::component_view(&v1.plan, card_v1, &[], &[], env.clone(), place).expect("v1 view");
        let view1_snapshot = view1.clone();
        let nested1_snapshot = nested1.clone();
        let remap1 = IdRemap::identity();

        // 1. Duplicate old pair key -> MalformedPairs.
        let k0 = key_by_id(&v1, "Card", "root_col");
        let k1 = key_by_id(&v1, "Card", "label");
        let err = adopt_component_view(
            &v1.plan,
            &v1.plan,
            card_v1,
            card_v1,
            &view1,
            &nested1,
            &remap1,
            100,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &[(k0, k0), (k0, k1)],
        )
        .expect_err("must refuse duplicate old pair");
        assert!(matches!(err, AdoptRefused::MalformedPairs(_)), "got {err:?}");

        // 2. Out-of-range element key -> MalformedPairs.
        let bad_key = ElementKey {
            component: card_v1,
            element: 999,
        };
        let err = adopt_component_view(
            &v1.plan,
            &v1.plan,
            card_v1,
            card_v1,
            &view1,
            &nested1,
            &remap1,
            100,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &[(k0, bad_key)],
        )
        .expect_err("must refuse out-of-range element key");
        assert!(matches!(err, AdoptRefused::MalformedPairs(_)), "got {err:?}");

        // 3. Mismatched root component name -> MissingComponent.
        let err = adopt_component_view(
            &v1.plan,
            &other.plan,
            card_v1,
            other_comp,
            &view1,
            &nested1,
            &remap1,
            100,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &[],
        )
        .expect_err("must refuse mismatched root component name");
        assert!(matches!(err, AdoptRefused::MissingComponent(_)), "got {err:?}");

        // 4. Incompatible state type change under PreserveLive -> IncompatibleState.
        let pairs_changed = pair_same_structure(&v1, &changed);
        let err = adopt_component_view(
            &v1.plan,
            &changed.plan,
            card_v1,
            card_changed,
            &view1,
            &nested1,
            &remap1,
            100,
            &[],
            SlotAdoptionPolicy::PreserveLive,
            env.clone(),
            place,
            &pairs_changed,
        )
        .expect_err("PreserveLive must refuse slot type change");
        assert!(matches!(err, AdoptRefused::IncompatibleState(_)), "got {err:?}");

        // Caller state is untouched and a subsequent valid adoption succeeds cleanly!
        assert_eq!(view1, view1_snapshot);
        assert_eq!(nested1, nested1_snapshot);
        let ok = adopt_component_view(
            &v1.plan,
            &changed.plan,
            card_v1,
            card_changed,
            &view1,
            &nested1,
            &remap1,
            100,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs_changed,
        )
        .expect("ReevaluateAtRest accepts slot type change cleanly");
        assert_eq!(ok.view.slots[0], Value::Number(Number::saturate(42.0)));
    }

    #[derive(Debug, PartialEq, Eq)]
    enum FullNxcbOp {
        Create { id: u64, kind: u16, parent: Option<u64>, after: Option<u64> },
        Move { id: u64, parent: Option<u64>, after: Option<u64> },
        Drop { id: u64, exit_def: Option<u64> },
        Play { motion: u64, def: u64 },
        PlayFollow { motion: u64, def: u64 },
    }

    fn decode_full_nxcb(ops: &[Operation]) -> Vec<FullNxcbOp> {
        const HEADER_LEN: usize = 24;
        const REF_ID: u32 = 2;
        let read_ref = |buf: &[u8], pos: usize| -> Option<u64> {
            let kind = u32::from_le_bytes(buf[pos..pos + 4].try_into().unwrap());
            (kind == REF_ID).then(|| u64::from_le_bytes(buf[pos + 4..pos + 12].try_into().unwrap()))
        };
        let mut out = Vec::new();
        for op in ops {
            if let Operation::Commands { buffer, .. } = op {
                assert_eq!(&buffer[0..4], b"NXCB");
                let total = u64::from_le_bytes(buffer[8..16].try_into().unwrap()) as usize;
                let mut off = HEADER_LEN;
                while off < total {
                    let tag = u16::from_le_bytes(buffer[off..off + 2].try_into().unwrap());
                    let len = u32::from_le_bytes(buffer[off + 4..off + 8].try_into().unwrap()) as usize;
                    match tag {
                        1 => {
                            // TAG_CREATE: id(8)@+8, kind(2)@+16, pad(2), parent(12)@+20, after(12)@+32
                            let id = u64::from_le_bytes(buffer[off + 8..off + 16].try_into().unwrap());
                            let kind = u16::from_le_bytes(buffer[off + 16..off + 18].try_into().unwrap());
                            let parent = read_ref(buffer, off + 20);
                            let after = if len >= 44 { read_ref(buffer, off + 32) } else { None };
                            out.push(FullNxcbOp::Create { id, kind, parent, after });
                        }
                        3 => {
                            // TAG_DROP: element(12)@+8, optional motion(def(12)@+20, ...)
                            if let Some(id) = read_ref(buffer, off + 8) {
                                let exit_def = if len >= 32 { read_ref(buffer, off + 20) } else { None };
                                out.push(FullNxcbOp::Drop { id, exit_def });
                            }
                        }
                        4 => {
                            // TAG_MOVE: id(12)@+8, parent(12)@+20, after(12)@+32
                            if let Some(id) = read_ref(buffer, off + 8) {
                                let parent = read_ref(buffer, off + 20);
                                let after = if len >= 44 { read_ref(buffer, off + 32) } else { None };
                                out.push(FullNxcbOp::Move { id, parent, after });
                            }
                        }
                        5 => {
                            // TAG_PLAY: motion(8)@+8, def(12)@+16
                            let motion = u64::from_le_bytes(buffer[off + 8..off + 16].try_into().unwrap());
                            let def = read_ref(buffer, off + 16).unwrap_or(0);
                            out.push(FullNxcbOp::Play { motion, def });
                        }
                        7 => {
                            // TAG_PLAY_FOLLOW: motion(8)@+8, source(12)@+16, def(12)@+28
                            let motion = u64::from_le_bytes(buffer[off + 8..off + 16].try_into().unwrap());
                            let def = read_ref(buffer, off + 28).unwrap_or(0);
                            out.push(FullNxcbOp::PlayFollow { motion, def });
                        }
                        _ => {}
                    }
                    off += len;
                }
            }
        }
        out
    }

    fn apply_nxcb_to_tree(
        ops: &[FullNxcbOp],
        high_water_mark: &mut u64,
        children: &mut BTreeMap<Option<u64>, Vec<u64>>,
        parent_of: &mut BTreeMap<u64, Option<u64>>,
        kinds: &mut BTreeMap<u64, u16>,
    ) {
        let mut batch_created: BTreeSet<u64> = BTreeSet::new();
        let mut batch_moved: BTreeSet<u64> = BTreeSet::new();
        for op in ops {
            match *op {
                FullNxcbOp::Create { id, kind, parent, after } => {
                    assert!(
                        id > *high_water_mark,
                        "IdNotAboveMark: Create id {id} must be strictly > high-water mark {}",
                        *high_water_mark
                    );
                    *high_water_mark = id;
                    batch_created.insert(id);
                    kinds.insert(id, kind);
                    if let Some(p) = parent {
                        let list = children.entry(Some(p)).or_default();
                        if let Some(a) = after {
                            let pos = list.iter().position(|&x| x == a).expect("Create after anchor must exist under parent");
                            list.insert(pos + 1, id);
                        } else {
                            list.insert(0, id);
                        }
                        parent_of.insert(id, Some(p));
                    }
                }
                FullNxcbOp::Move { id, parent, after } => {
                    assert!(!batch_created.contains(&id), "MoveNewObject: moved id {id} created in same batch");
                    assert!(batch_moved.insert(id), "MoveTwice: moved id {id} twice in same batch");
                    if let Some(old_p) = parent_of.remove(&id)
                        && let Some(old_list) = children.get_mut(&old_p)
                    {
                        old_list.retain(|&x| x != id);
                    }
                    let list = children.entry(parent).or_default();
                    if let Some(a) = after {
                        let pos = list.iter().position(|&x| x == a).expect("Move after anchor must exist under parent");
                        list.insert(pos + 1, id);
                    } else {
                        list.insert(0, id);
                    }
                    parent_of.insert(id, parent);
                }
                FullNxcbOp::Drop { id, .. } => {
                    if let Some(old_p) = parent_of.remove(&id)
                        && let Some(old_list) = children.get_mut(&old_p)
                    {
                        old_list.retain(|&x| x != id);
                    }
                    children.remove(&Some(id));
                }
                FullNxcbOp::Play { .. } | FullNxcbOp::PlayFollow { .. } => {}
            }
        }
    }

    #[test]
    fn adopt_component_view_keeps_hidden_keep_if_child_unmounted() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let make_src = |shown: bool| {
            format!(
                r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Badge
  state count = 7
  view
    text "Kept" id="badge_txt"

component Card
  state shown = {shown}
  view
    column id="root_col"
      keep if shown
        Badge
"##
            )
        };

        let v_true = build_empty(&make_src(true), "opened");
        let v_false = build_empty(&make_src(false), "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_true = component_by_name(&v_true.plan, "Card");
        let card_false = component_by_name(&v_false.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v_true.plan, card_true, &[], &[], env.clone(), place).expect("v_true");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "keep_if init");
        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        assert_eq!(nested1.len(), 1);
        assert!(nested1[0].state.made_with.is_some());

        // 1. Adopt shown=true -> shown=false: hides Badge, retaining logical state in `nested`
        //    with `made_with: None` and parent `showing[0] == None`.
        let pairs_tf = pair_same_structure(&v_true, &v_false);
        let hidden = adopt_component_view(
            &v_true.plan,
            &v_false.plan,
            card_true,
            card_false,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &pairs_tf,
        )
        .expect("adopt true -> false");
        apply_ops_to_live_scene(&mut live_scene, &hidden.operations, "keep_if true->false");
        assert_eq!(hidden.nested.len(), 1, "keep if retains hidden child node");
        assert_eq!(hidden.view.showing[0], None, "keep if region must not be showing");
        assert_eq!(hidden.nested[0].state.made_with, None, "hidden keep if child must have made_with=None");

        // 2. Adopt unchanged shown=false -> shown=false: MUST NOT create Badge or set made_with!
        let pairs_ff = pair_same_structure(&v_false, &v_false);
        let still_hidden = adopt_component_view(
            &v_false.plan,
            &v_false.plan,
            card_false,
            card_false,
            &hidden.view,
            &hidden.nested,
            &hidden.remap,
            hidden.next_engine_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &pairs_ff,
        )
        .expect("adopt false -> false");
        apply_ops_to_live_scene(&mut live_scene, &still_hidden.operations, "keep_if false->false");
        let ops_ff = decode_full_nxcb(&still_hidden.operations);
        assert!(
            !ops_ff.iter().any(|op| matches!(op, FullNxcbOp::Create { .. })),
            "re-adopting a hidden keep-if child must emit zero Create commands, got {ops_ff:?}"
        );
        assert_eq!(still_hidden.view.showing[0], None);
        assert_eq!(still_hidden.nested.len(), 1);
        assert_eq!(
            still_hidden.nested[0].state.made_with, None,
            "hidden keep-if child must remain unmounted (made_with=None)"
        );

        // 3. Adopt shown=false -> shown=true: mounts Badge cleanly on demand.
        let pairs_ft = pair_same_structure(&v_false, &v_true);
        let reshown = adopt_component_view(
            &v_false.plan,
            &v_true.plan,
            card_false,
            card_true,
            &still_hidden.view,
            &still_hidden.nested,
            &still_hidden.remap,
            still_hidden.next_engine_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs_ft,
        )
        .expect("adopt false -> true");
        apply_ops_to_live_scene(&mut live_scene, &reshown.operations, "keep_if false->true");
        assert_eq!(reshown.view.showing[0], Some(0));
        assert!(reshown.nested[0].state.made_with.is_some());
        let ops_ft = decode_full_nxcb(&reshown.operations);
        assert!(
            ops_ft.iter().any(|op| matches!(op, FullNxcbOp::Create { .. })),
            "showing keep-if child again must emit Create commands"
        );
    }

    #[test]
    fn adopt_component_view_drops_descendants_of_removed_transparent_wrapper() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let header = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Badge
  view
    text "Inside" id="badge_txt"

component InnerWrap
  view
    Badge

component OuterWrap
  view
    InnerWrap

component BoxWrap
  view
    column id="box_col"
      Badge
"##;
        let src_v1 = format!(
            r##"{header}
component Card
  view
    column id="root_col"
      OuterWrap
      BoxWrap
"##
        );
        let src_v2 = format!(
            r##"{header}
component Card
  view
    column id="root_col"
"##
        );

        let v1 = build_empty(&src_v1, "opened");
        let v2 = build_empty(&src_v2, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_v1 = component_by_name(&v1.plan, "Card");
        let card_v2 = component_by_name(&v2.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card_v1, &[], &[], env.clone(), place).expect("v1");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "transparent_wrapper init");
        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        // nested1: OuterWrap (0) -> InnerWrap (1) -> Badge (2); BoxWrap (3) -> Badge (4).
        assert_eq!(nested1.len(), 5);
        let transparent_badge_root = nested1[2].state.made_with.expect("transparent Badge live root");
        let box_wrap_col_root = nested1[3].state.made_with.expect("BoxWrap column live root");
        let box_badge_root = nested1[4].state.made_with.expect("BoxWrap Badge live root");

        let pairs = vec![(key_by_id(&v1, "Card", "root_col"), key_by_id(&v2, "Card", "root_col"))];
        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card_v1,
            card_v2,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs,
        )
        .expect("adopt removing transparent and non-transparent wrappers");
        apply_ops_to_live_scene(&mut live_scene, &adopted.operations, "transparent_wrapper adopt");
        assert!(live_scene.collect_subtree_text(0).is_empty());

        assert!(adopted.nested.is_empty());
        let ops = decode_full_nxcb(&adopted.operations);
        let dropped_ids: Vec<u64> = ops
            .iter()
            .filter_map(|op| match op {
                FullNxcbOp::Drop { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        assert!(
            dropped_ids.contains(&transparent_badge_root),
            "Badge inside removed transparent OuterWrap->InnerWrap chain MUST be dropped; got drops={dropped_ids:?}"
        );
        assert!(
            dropped_ids.contains(&box_wrap_col_root),
            "BoxWrap's own column root MUST be dropped; got drops={dropped_ids:?}"
        );
        assert!(
            !dropped_ids.contains(&box_badge_root),
            "Badge inside dropped BoxWrap column must NOT be double-dropped; got drops={dropped_ids:?}"
        );
    }

    #[test]
    fn adopt_component_view_reconciles_sibling_order_across_component_content_groups() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let header = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Badge
  view
    text "B" id="badge_txt"
"##;
        let src_v1 = format!(
            r##"{header}
component Card
  view
    column id="root_col"
      text "Hi" id="hi"
      Badge
"##
        );
        let src_v2 = format!(
            r##"{header}
component Card
  view
    column id="root_col"
      Badge
      text "Hi" id="hi"
"##
        );
        let src_v3 = format!(
            r##"{header}
component Card
  view
    column id="root_col"
      text "Hi" id="hi"
      text "Mid" id="mid"
      Badge
"##
        );

        let v1 = build_empty(&src_v1, "opened");
        let v2 = build_empty(&src_v2, "opened");
        let v3 = build_empty(&src_v3, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_v1 = component_by_name(&v1.plan, "Card");
        let card_v2 = component_by_name(&v2.plan, "Card");
        let card_v3 = component_by_name(&v3.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card_v1, &[], &[], env.clone(), place).expect("v1");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut hwm = 0u64;
        let mut children: BTreeMap<Option<u64>, Vec<u64>> = BTreeMap::new();
        let mut parent_of: BTreeMap<u64, Option<u64>> = BTreeMap::new();
        let mut kinds: BTreeMap<u64, u16> = BTreeMap::new();
        let layout_children = |children: &BTreeMap<Option<u64>, Vec<u64>>, kinds: &BTreeMap<u64, u16>, p: u64| -> Vec<u64> {
            children
                .get(&Some(p))
                .into_iter()
                .flatten()
                .copied()
                .filter(|id| kinds.get(id) == Some(&409))
                .collect()
        };
        apply_nxcb_to_tree(&decode_full_nxcb(&init_ops), &mut hwm, &mut children, &mut parent_of, &mut kinds);
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "sibling_order init");

        let remap1 = IdRemap::identity();
        let root_id = component_view_element_engine_ids(&v1, "Card", "root_col", &view1, &remap1)[0];
        let hi_id = component_view_element_engine_ids(&v1, "Card", "hi", &view1, &remap1)[0];
        let badge_id = nested1[0].state.made_with.expect("badge root id");
        assert_eq!(
            layout_children(&children, &kinds, root_id),
            vec![hi_id, badge_id],
            "initial child order must be [hi, badge]"
        );

        // 1. Reorder [text "Hi", Badge] -> [Badge, text "Hi"].
        let pairs_12 = vec![
            (key_by_id(&v1, "Card", "root_col"), key_by_id(&v2, "Card", "root_col")),
            (key_by_id(&v1, "Card", "hi"), key_by_id(&v2, "Card", "hi")),
            (key_by_id(&v1, "Badge", "badge_txt"), key_by_id(&v2, "Badge", "badge_txt")),
        ];
        let adopted2 = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card_v1,
            card_v2,
            &view1,
            &nested1,
            &remap1,
            hwm + 1,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &pairs_12,
        )
        .expect("adopt [hi, Badge] -> [Badge, hi]");
        let ops2 = decode_full_nxcb(&adopted2.operations);
        assert!(
            ops2.iter().any(|op| matches!(op, FullNxcbOp::Move { .. })),
            "cross-group reorder MUST emit MoveId, got {ops2:?}"
        );
        apply_nxcb_to_tree(&ops2, &mut hwm, &mut children, &mut parent_of, &mut kinds);
        apply_ops_to_live_scene(&mut live_scene, &adopted2.operations, "sibling_order v1->v2");
        assert_eq!(live_scene_box_children(&live_scene, root_id), vec![badge_id, hi_id]);
        assert_eq!(
            layout_children(&children, &kinds, root_id),
            vec![badge_id, hi_id],
            "after v1->v2 child order must be [badge, hi]"
        );

        // 2. Simultaneous cross-group reorder + new element insertion: [Badge, hi] -> [hi, Mid, Badge].
        //    Verifies zero MoveNewObject, zero MoveTwice, and exact final sibling order!
        let pairs_23 = vec![
            (key_by_id(&v2, "Card", "root_col"), key_by_id(&v3, "Card", "root_col")),
            (key_by_id(&v2, "Card", "hi"), key_by_id(&v3, "Card", "hi")),
            (key_by_id(&v2, "Badge", "badge_txt"), key_by_id(&v3, "Badge", "badge_txt")),
        ];
        let adopted3 = adopt_component_view(
            &v2.plan,
            &v3.plan,
            card_v2,
            card_v3,
            &adopted2.view,
            &adopted2.nested,
            &adopted2.remap,
            adopted2.next_engine_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs_23,
        )
        .expect("adopt [Badge, hi] -> [hi, Mid, Badge]");
        let ops3 = decode_full_nxcb(&adopted3.operations);
        apply_nxcb_to_tree(&ops3, &mut hwm, &mut children, &mut parent_of, &mut kinds);
        apply_ops_to_live_scene(&mut live_scene, &adopted3.operations, "sibling_order v2->v3");
        let mid_id = component_view_element_engine_ids(&v3, "Card", "mid", &adopted3.view, &adopted3.remap)[0];
        assert_eq!(
            layout_children(&children, &kinds, root_id),
            vec![hi_id, mid_id, badge_id],
            "after v2->v3 child order must be [hi, mid, badge]"
        );
    }

    #[test]
    fn adopt_component_view_preserve_live_initializes_new_slots_from_updated_root_props() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let header = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card(subtitle="Sub0") presentation="cover"
"##;
        let src_v1 = format!(
            r##"{header}
component Card
  props
    subtitle: string
  state counter = 1
  view
    column id="root_col"
      text `${{subtitle}}` id="sub_txt"
"##
        );
        let src_v2 = format!(
            r##"{header}
component Card
  props
    subtitle: string
  state counter = 1
  state derived = subtitle
  view
    column id="root_col"
      text `${{subtitle}}` id="sub_txt"
      text `${{derived}}` id="derived_txt"
"##
        );

        let v1 = build_empty(&src_v1, "opened");
        let v2 = build_empty(&src_v2, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_v1 = component_by_name(&v1.plan, "Card");
        let card_v2 = component_by_name(&v2.plan, "Card");

        let (view1, nested1, init_writes) = nux_machine::component_view(
            &v1.plan,
            card_v1,
            &[(0, Value::Text("Old".to_owned()))],
            &[(0, Value::Number(Number::saturate(42.0)))],
            env.clone(),
            place,
        )
        .expect("v1");
        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let pairs = vec![
            (key_by_id(&v1, "Card", "root_col"), key_by_id(&v2, "Card", "root_col")),
            (key_by_id(&v1, "Card", "sub_txt"), key_by_id(&v2, "Card", "sub_txt")),
        ];

        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card_v1,
            card_v2,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[(0, Value::Text("New".to_owned()))],
            SlotAdoptionPolicy::PreserveLive,
            env,
            place,
            &pairs,
        )
        .expect("PreserveLive adopt adding derived slot while updating root prop");

        assert_eq!(adopted.view.props[0], Value::Text("New".to_owned()));
        assert_eq!(
            adopted.view.slots[0],
            Value::Number(Number::saturate(42.0)),
            "existing live slot `counter` must be preserved"
        );
        assert_eq!(
            adopted.view.slots[1],
            Value::Text("New".to_owned()),
            "newly added slot `derived = subtitle` must initialize from updated prop `New`, not `Old`"
        );
    }

    #[test]
    fn adopt_component_view_exit_defs_high_water_mark_and_retention() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let make_src = |shown: bool, extra_label: bool| {
            let extra = if extra_label { "\n      text \"Extra\" id=\"extra\"" } else { "" };
            format!(
                r##"
routes nav
  card "/"

event client opened()

keyframes fade_out
  0% opacity=1
  100% opacity=0

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state shown = {shown}
  view
    column id="root_col"
      if shown
        box id="chip" width=40 height=20 -primer-exit-animation="fade_out 200ms linear"{extra}
"##
            )
        };

        let v1 = build_empty(&make_src(true, false), "opened");
        let v1_extra = build_empty(&make_src(true, true), "opened");
        let v_hidden = build_empty(&make_src(false, false), "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_v1 = component_by_name(&v1.plan, "Card");
        let card_extra = component_by_name(&v1_extra.plan, "Card");
        let card_hidden = component_by_name(&v_hidden.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card_v1, &[], &[], env.clone(), place).expect("v1");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene_extra = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene_extra, &init_ops, "exit_defs_extra init");
        let mut live_scene_hide = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene_hide, &init_ops, "exit_defs_hide init");
        assert_eq!(view1.exit_defs.len(), 1, "expected 1 multi-part exit_def on v1");
        let exit_def_id = view1.exit_defs[0].1;
        let max_init_create = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        // Verify exit_def occupies multiple IDs past `exit_def_id` (or spans full objects range).
        assert!(max_init_create >= exit_def_id);

        // 1. Finding 6: Pass `next_engine_id = 1` (forcing `max_live_engine_id` to compute the HWM)
        //    and add a new element -> every Create ID must be strictly > max_init_create!
        let pairs_extra = vec![
            (key_by_id(&v1, "Card", "root_col"), key_by_id(&v1_extra, "Card", "root_col")),
            (key_by_id(&v1, "Card", "chip"), key_by_id(&v1_extra, "Card", "chip")),
        ];
        let adopted_extra = adopt_component_view(
            &v1.plan,
            &v1_extra.plan,
            card_v1,
            card_extra,
            &view1,
            &nested1,
            &IdRemap::identity(),
            1, // intentionally low to exercise `max_live_engine_id`
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &pairs_extra,
        )
        .expect("adopt with low next_engine_id");
        apply_ops_to_live_scene(&mut live_scene_extra, &adopted_extra.operations, "exit_defs_extra adopt");
        let ops_extra = decode_full_nxcb(&adopted_extra.operations);
        let min_new_create = ops_extra
            .iter()
            .filter_map(|op| match op {
                FullNxcbOp::Create { id, .. } => Some(*id),
                _ => None,
            })
            .min()
            .expect("expected Create for Extra label");
        assert!(
            min_new_create > max_init_create,
            "new Create id {min_new_create} collided with multi-part exit_def ending at {max_init_create}"
        );
        assert_eq!(
            adopted_extra.view.exit_defs,
            vec![(view1.exit_defs[0].0, exit_def_id)],
            "unchanged exit_def must be retained"
        );

        // 2. Finding 7: No-op adoption while shown=true retains `exit_defs` with ZERO Create ops,
        //    and a subsequent hide (shown=true -> false) emits Drop WITH `exit_def = Some(exit_def_id)`!
        let pairs_noop = pair_same_structure(&v1, &v1);
        let noop = adopt_component_view(
            &v1.plan,
            &v1.plan,
            card_v1,
            card_v1,
            &view1,
            &nested1,
            &IdRemap::identity(),
            max_init_create + 1,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &pairs_noop,
        )
        .expect("no-op adopt of visible exit-animated arm");
        apply_ops_to_live_scene(&mut live_scene_hide, &noop.operations, "exit_defs noop adopt");
        assert!(
            noop.operations.is_empty(),
            "no-op adopt with exit_def must emit zero operations, got {:?}",
            decode_full_nxcb(&noop.operations)
        );
        assert_eq!(noop.view.exit_defs.len(), 1);
        assert_eq!(noop.view.exit_defs[0].1, exit_def_id);

        let pairs_hide = vec![(key_by_id(&v1, "Card", "root_col"), key_by_id(&v_hidden, "Card", "root_col"))];
        let hidden = adopt_component_view(
            &v1.plan,
            &v_hidden.plan,
            card_v1,
            card_hidden,
            &noop.view,
            &noop.nested,
            &noop.remap,
            noop.next_engine_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs_hide,
        )
        .expect("hide after no-op adopt");
        apply_ops_to_live_scene(&mut live_scene_hide, &hidden.operations, "exit_defs hide adopt");
        let ops_hide = decode_full_nxcb(&hidden.operations);
        assert!(
            ops_hide.iter().any(|op| matches!(op, FullNxcbOp::Drop { exit_def: Some(def), .. } if *def == exit_def_id)),
            "hiding arm after no-op adopt MUST play retained exit animation {exit_def_id}, got {ops_hide:?}"
        );
    }

    #[test]
    fn adopt_component_view_reuses_unchanged_motion_and_follow_defs() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let src = r##"
routes nav
  card "/"

event client opened()

keyframes fade_in
  0% opacity=0
  100% opacity=1

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="custom"

component Card
  view
    column id="root_col" animation="fade_in" animation-timeline="-primer-presentation"
      box id="pulse" width=60 height=30 animation="fade_in 300ms linear"
"##;

        let v1 = build_empty(src, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card = component_by_name(&v1.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card, &[], &[], env.clone(), place).expect("v1");
        assert_eq!(view1.motion_defs.len(), 1, "expected 1 motion_def");
        assert_eq!(view1.follow_defs.len(), 1, "expected 1 follow_def");
        let orig_motion_def = view1.motion_defs[0];
        let orig_follow_def = view1.follow_defs[0];
        let max_init_id = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                Write::Play { motion, .. } | Write::PlayFollow { motion, .. } => Some(*motion),
                _ => None,
            })
            .max()
            .unwrap_or(0);

        let pairs = pair_same_structure(&v1, &v1);
        let adopted = adopt_component_view(
            &v1.plan,
            &v1.plan,
            card,
            card,
            &view1,
            &nested1,
            &IdRemap::identity(),
            max_init_id + 1,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs,
        )
        .expect("no-op adopt with motion + follow defs");

        let ops = decode_full_nxcb(&adopted.operations);
        assert!(
            !ops.iter().any(|op| matches!(op, FullNxcbOp::Create { .. })),
            "unchanged motion_defs & follow_defs must be reused with ZERO parentless Create ops, got {ops:?}"
        );
        assert_eq!(adopted.view.motion_defs, vec![orig_motion_def]);
        assert_eq!(adopted.view.follow_defs, vec![orig_follow_def]);
        assert!(
            adopted.next_engine_id <= max_init_id + 4,
            "next_engine_id should only advance by restarted Play/PlayFollow IDs, not leaked defs ({} -> {})",
            max_init_id + 1,
            adopted.next_engine_id
        );
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "motion_follow init");
        apply_ops_to_live_scene(&mut live_scene, &adopted.operations, "motion_follow noop adopt");
    }

    #[test]
    fn adopt_component_view_unpaired_hiding_arm_has_no_drop_new_object_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let make_src = |shown: bool, with_exit: bool| {
            let exit_attr = if with_exit {
                " -primer-exit-animation=\"fade_out 200ms linear\""
            } else {
                ""
            };
            format!(
                r##"
routes nav
  card "/"

event client opened()

keyframes fade_out
  0% opacity=1
  100% opacity=0

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state shown = {shown}
  view
    column id="root_col"
      if shown
        box id="chip" width=40 height=20{exit_attr}
"##
            )
        };

        for with_exit in [false, true] {
            let v1 = build_empty(&make_src(true, with_exit), "opened");
            let v2 = build_empty(&make_src(false, with_exit), "opened");
            let env = nux_machine::Environment::default();
            let place = nux_machine::Place::default();
            let card_v1 = component_by_name(&v1.plan, "Card");
            let card_v2 = component_by_name(&v2.plan, "Card");

            let (view1, nested1, init_writes) =
                nux_machine::component_view(&v1.plan, card_v1, &[], &[], env.clone(), place).expect("v1");
            let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
            let mut scene = nux_engine::Scene::with_size(400.0, 800.0);
            apply_ops_to_live_scene(&mut scene, &init_ops, "unpaired_hiding_arm init");
            let next_id = init_writes
                .iter()
                .filter_map(|w| match w {
                    Write::Create { id, .. } => Some(*id),
                    _ => None,
                })
                .max()
                .unwrap_or(0)
                + 1;

            // Pair ONLY `root_col`, leaving `chip` unpaired while `shown` flips true -> false.
            let pairs = vec![(key_by_id(&v1, "Card", "root_col"), key_by_id(&v2, "Card", "root_col"))];
            let adopted = adopt_component_view(
                &v1.plan,
                &v2.plan,
                card_v1,
                card_v2,
                &view1,
                &nested1,
                &IdRemap::identity(),
                next_id,
                &[],
                SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
                env,
                place,
                &pairs,
            )
            .expect("adopt hiding unpaired arm");

            apply_ops_to_live_scene(&mut scene, &adopted.operations, "unpaired_hiding_arm adopt");
            let ops = decode_full_nxcb(&adopted.operations);
            assert!(
                !ops.iter().any(|op| matches!(op, FullNxcbOp::Create { .. })),
                "hiding an unpaired arm (with_exit={with_exit}) must emit zero transient Create ops, got {ops:?}"
            );
            assert_eq!(adopted.view.showing[0], None);
            if with_exit {
                let exit_def_id = view1.exit_defs[0].1;
                assert!(
                    ops.iter().any(|op| matches!(op, FullNxcbOp::Drop { exit_def: Some(def), .. } if *def == exit_def_id)),
                    "hiding exit-animated arm must still play exit animation {exit_def_id}, got {ops:?}"
                );
            } else {
                let root_id = component_view_element_engine_ids(&v2, "Card", "root_col", &adopted.view, &adopted.remap)[0];
                assert!(live_scene_box_children(&scene, root_id).is_empty());
            }
        }
    }

    #[test]
    fn adopt_component_view_unwrap_rescued_child_updates_constant_and_reactive_text_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let header = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"
"##;
        let src_v1 = format!(
            r##"{header}
component Card
  state label = "BeforeReactive"
  view
    column id="root_col"
      box id="wrap_const"
        text "BeforeConst" id="const_txt"
      box id="wrap_react"
        text `${{label}}` id="react_txt"
"##
        );
        let src_v2 = format!(
            r##"{header}
component Card
  state label = "AfterReactive"
  view
    column id="root_col"
      text "AfterConst" id="const_txt"
      text `${{label}}` id="react_txt"
"##
        );

        let v1 = build_empty(&src_v1, "opened");
        let v2 = build_empty(&src_v2, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_v1 = component_by_name(&v1.plan, "Card");
        let card_v2 = component_by_name(&v2.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card_v1, &[], &[], env.clone(), place).expect("v1");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut scene, &init_ops, "unwrap_update init");
        assert_eq!(scene.collect_subtree_text(0), vec!["BeforeConst".to_owned(), "BeforeReactive".to_owned()]);

        let next_id = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let remap1 = IdRemap::identity();
        let const_ids_1 = component_view_element_engine_ids(&v1, "Card", "const_txt", &view1, &remap1);
        let react_ids_1 = component_view_element_engine_ids(&v1, "Card", "react_txt", &view1, &remap1);
        let root_id = component_view_element_engine_ids(&v1, "Card", "root_col", &view1, &remap1)[0];

        let pairs = vec![
            (key_by_id(&v1, "Card", "root_col"), key_by_id(&v2, "Card", "root_col")),
            (key_by_id(&v1, "Card", "const_txt"), key_by_id(&v2, "Card", "const_txt")),
            (key_by_id(&v1, "Card", "react_txt"), key_by_id(&v2, "Card", "react_txt")),
        ];
        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card_v1,
            card_v2,
            &view1,
            &nested1,
            &remap1,
            next_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs,
        )
        .expect("unwrap + update both constant and reactive text");

        apply_ops_to_live_scene(&mut scene, &adopted.operations, "unwrap_update adopt");
        assert_eq!(component_view_element_engine_ids(&v2, "Card", "const_txt", &adopted.view, &adopted.remap), const_ids_1);
        assert_eq!(component_view_element_engine_ids(&v2, "Card", "react_txt", &adopted.view, &adopted.remap), react_ids_1);
        assert_eq!(live_scene_box_children(&scene, root_id), vec![const_ids_1[0], react_ids_1[0]]);
        assert_eq!(scene.collect_subtree_text(0), vec!["AfterConst".to_owned(), "AfterReactive".to_owned()]);
    }

    #[test]
    fn adopt_component_view_recreated_holder_suppresses_redundant_arm_drops_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let header = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Badge
  view
    text "UnpairedBadge" id="badge_txt"
"##;
        let src_v1 = format!(
            r##"{header}
component Card
  state shown = true
  view
    column id="root_col" opacity=0.5
      if shown
        box id="arm_box" width=40 height=20
          text "Rescued" id="rescued_txt"
      if shown
        box id="unpaired_arm_box" width=20 height=20
      Badge
"##
        );
        let src_v2 = format!(
            r##"{header}
component Card
  state shown = true
  view
    column id="root_col"
      if shown
        box id="arm_box_v2" width=50 height=20
          text "Rescued" id="rescued_txt"
      if shown
        box id="unpaired_arm_box_v2" width=30 height=20
      Badge
"##
        );

        let v1 = build_empty(&src_v1, "opened");
        let v2 = build_empty(&src_v2, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_v1 = component_by_name(&v1.plan, "Card");
        let card_v2 = component_by_name(&v2.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card_v1, &[], &[], env.clone(), place).expect("v1");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut scene, &init_ops, "recreated_holder init");
        let next_id = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let remap1 = IdRemap::identity();
        let rescued_ids_1 = component_view_element_engine_ids(&v1, "Card", "rescued_txt", &view1, &remap1);

        // Pair `root_col` (opacity removed -> recreated!) and `rescued_txt` (rescued into new arm_box_v2),
        // leaving `arm_box`, `unpaired_arm_box`, and `Badge`'s `badge_txt` unpaired!
        let pairs = vec![
            (key_by_id(&v1, "Card", "root_col"), key_by_id(&v2, "Card", "root_col")),
            (key_by_id(&v1, "Card", "rescued_txt"), key_by_id(&v2, "Card", "rescued_txt")),
        ];
        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card_v1,
            card_v2,
            &view1,
            &nested1,
            &remap1,
            next_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs,
        )
        .expect("adopt recreated holder with unpaired arm boxes");

        apply_ops_to_live_scene(&mut scene, &adopted.operations, "recreated_holder adopt");
        assert_eq!(component_view_element_engine_ids(&v2, "Card", "rescued_txt", &adopted.view, &adopted.remap), rescued_ids_1);
        assert_eq!(scene.collect_subtree_text(0), vec!["Rescued".to_owned(), "UnpairedBadge".to_owned()]);
    }

    #[test]
    fn adopt_component_view_preserve_live_nested_added_slot_uses_updated_placement_props() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let header = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"
"##;
        let src_v1 = format!(
            r##"{header}
component Badge
  props
    prefix: string
  state taps = 1
  view
    column id="badge_col"
      text `${{prefix}}` id="prefix_txt"

component Card
  view
    column id="root_col"
      Badge(prefix="Old")
"##
        );
        let src_v2 = format!(
            r##"{header}
component Badge
  props
    prefix: string
  state taps = 1
  state derived = prefix
  view
    column id="badge_col"
      text `${{prefix}}` id="prefix_txt"
      text `${{derived}}` id="derived_txt"

component Card
  view
    column id="root_col"
      Badge(prefix="New")
"##
        );

        let v1 = build_empty(&src_v1, "opened");
        let v2 = build_empty(&src_v2, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_v1 = component_by_name(&v1.plan, "Card");
        let card_v2 = component_by_name(&v2.plan, "Card");

        let (view1, mut nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card_v1, &[], &[], env.clone(), place).expect("v1");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut scene, &init_ops, "nested_placement_props init");

        // Simulate a mutated live slot on Badge (`taps = 5`) before adoption.
        nested1[0].state.slots[0] = Value::Number(Number::saturate(5.0));
        let next_id = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let pairs = vec![
            (key_by_id(&v1, "Card", "root_col"), key_by_id(&v2, "Card", "root_col")),
            (key_by_id(&v1, "Badge", "badge_col"), key_by_id(&v2, "Badge", "badge_col")),
            (key_by_id(&v1, "Badge", "prefix_txt"), key_by_id(&v2, "Badge", "prefix_txt")),
        ];

        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card_v1,
            card_v2,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next_id,
            &[],
            SlotAdoptionPolicy::PreserveLive,
            env,
            place,
            &pairs,
        )
        .expect("PreserveLive nested adopt with updated placement prop");

        apply_ops_to_live_scene(&mut scene, &adopted.operations, "nested_placement_props adopt");
        assert_eq!(adopted.nested.len(), 1);
        assert_eq!(adopted.nested[0].state.props[0], Value::Text("New".to_owned()));
        assert_eq!(
            adopted.nested[0].state.slots[0],
            Value::Number(Number::saturate(5.0)),
            "existing live child slot `taps` must be preserved"
        );
        assert_eq!(
            adopted.nested[0].state.slots[1],
            Value::Text("New".to_owned()),
            "newly added child slot `derived = prefix` must initialize from updated placement prop `New`, not `Old`"
        );
        assert_eq!(scene.collect_subtree_text(0), vec!["New".to_owned(), "New".to_owned()]);
    }

    #[test]
    fn adopt_component_view_unmounted_keep_if_child_clears_stale_inner_if_visibility_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        let make_src = |outer: bool, inner: bool| {
            format!(
                r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Child
  props
    inner: boolean
  state saved = 9
  view
    column id="child_col"
      if inner
        text "InnerOn" id="inner_txt"

component Card
  state outer = {outer}
  state inner = {inner}
  view
    column id="root_col"
      keep if outer
        Child(inner=inner)
"##
            )
        };

        let v_tt = build_empty(&make_src(true, true), "opened");
        let v_ft = build_empty(&make_src(false, true), "opened");
        let v_tf = build_empty(&make_src(true, false), "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_tt = component_by_name(&v_tt.plan, "Card");
        let card_ft = component_by_name(&v_ft.plan, "Card");
        let card_tf = component_by_name(&v_tf.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v_tt.plan, card_tt, &[], &[], env.clone(), place).expect("v_tt");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut scene, &init_ops, "keep_if_inner init");
        assert_eq!(scene.collect_subtree_text(0), vec!["InnerOn".to_owned()]);
        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;

        // 1. Hide outer `keep if` (outer=true -> false) while inner was visible.
        let hidden1 = adopt_component_view(
            &v_tt.plan,
            &v_ft.plan,
            card_tt,
            card_ft,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &pair_same_structure(&v_tt, &v_ft),
        )
        .expect("hide keep-if child with visible inner if");
        apply_ops_to_live_scene(&mut scene, &hidden1.operations, "keep_if_inner hide");
        assert!(scene.collect_subtree_text(0).is_empty());
        assert_eq!(hidden1.nested[0].state.made_with, None);

        // 2. Re-adopt while still hidden: must not create anything or leave stale inner showing.
        let hidden2 = adopt_component_view(
            &v_ft.plan,
            &v_ft.plan,
            card_ft,
            card_ft,
            &hidden1.view,
            &hidden1.nested,
            &hidden1.remap,
            hidden1.next_engine_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &pair_same_structure(&v_ft, &v_ft),
        )
        .expect("no-op adopt while hidden");
        assert!(
            !decode_full_nxcb(&hidden2.operations)
                .iter()
                .any(|op| matches!(op, FullNxcbOp::Create { .. })),
            "still-hidden keep-if child must emit zero Creates"
        );
        assert_eq!(hidden2.nested[0].state.showing[0], None);

        // 3. Re-show outer `keep if` with inner=false: must NOT fault with mismatch!
        let reshown = adopt_component_view(
            &v_ft.plan,
            &v_tf.plan,
            card_ft,
            card_tf,
            &hidden2.view,
            &hidden2.nested,
            &hidden2.remap,
            hidden2.next_engine_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pair_same_structure(&v_ft, &v_tf),
        )
        .expect("re-show keep-if child with inner=false");
        apply_ops_to_live_scene(&mut scene, &reshown.operations, "keep_if_inner reshow");
        assert_eq!(reshown.view.showing[0], Some(0));
        assert!(reshown.nested[0].state.made_with.is_some());
        assert_eq!(reshown.nested[0].state.showing[0], None);
        assert!(scene.collect_subtree_text(0).is_empty());
    }

    #[test]
    fn adopt_component_view_reconciles_sibling_order_beyond_64_nested_boxes_in_live_scene() {
        // Run with an 8 MiB stack so unoptimized debug builds of `taffy` / `primer_compile`
        // over 72 nested layout boxes never overflow the default 2 MiB Rust test thread stack.
        std::thread::Builder::new()
            .name("deep-72-box-adopt".to_owned())
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

                let make_chain = |comp_name: &str, prefix: &str, depth: usize, leaf_body: &str| {
                    let mut s = format!("component {comp_name}\n  view\n");
                    for d in 0..depth {
                        let indent = "  ".repeat(d + 2);
                        s.push_str(&format!("{indent}column id=\"{prefix}_{d}\"\n"));
                    }
                    let leaf_indent = "  ".repeat(depth + 2);
                    for line in leaf_body.lines() {
                        s.push_str(&format!("{leaf_indent}{line}\n"));
                    }
                    s
                };
                let make_deep = |badge_first: bool| {
                    let leaf_body = if badge_first {
                        "Badge\ntext \"DeepHi\" id=\"hi\""
                    } else {
                        "text \"DeepHi\" id=\"hi\"\nBadge"
                    };
                    // 3 chained components * 24 nested columns = 72 nested layout boxes (> MAX_TYPE_DEPTH = 64)!
                    format!(
                        r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Badge
  view
    text "DeepBadge" id="badge_txt"

{}
{}
{}
"##,
                        make_chain("Leaf", "l", 24, leaf_body),
                        make_chain("Mid", "m", 24, "Leaf"),
                        make_chain("Card", "c", 24, "Mid"),
                    )
                };

                let v1 = build_empty(&make_deep(false), "opened");
                let v2 = build_empty(&make_deep(true), "opened");
                let env = nux_machine::Environment::default();
                let place = nux_machine::Place::default();
                let card_v1 = component_by_name(&v1.plan, "Card");
                let card_v2 = component_by_name(&v2.plan, "Card");

                let (view1, nested1, init_writes) =
                    nux_machine::component_view(&v1.plan, card_v1, &[], &[], env.clone(), place)
                        .expect("v1 deep");
                let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
                let mut scene = nux_engine::Scene::with_size(400.0, 800.0);
                apply_ops_to_live_scene(&mut scene, &init_ops, "deep_72 init");
                let next_id = init_writes
                    .iter()
                    .filter_map(|w| match w {
                        Write::Create { id, .. } => Some(*id),
                        _ => None,
                    })
                    .max()
                    .unwrap_or(0)
                    + 1;
                let remap1 = IdRemap::identity();
                // nested1: [0] = Mid, [1] = Leaf, [2] = Badge
                let leaf_col_id = component_view_element_engine_ids(
                    &v1,
                    "Leaf",
                    "l_23",
                    &nested1[1].state,
                    &remap1,
                )[0];
                let hi_id = component_view_element_engine_ids(
                    &v1,
                    "Leaf",
                    "hi",
                    &nested1[1].state,
                    &remap1,
                )[0];
                let badge_id = nested1[2].state.made_with.expect("badge root");
                assert_eq!(live_scene_box_children(&scene, leaf_col_id), vec![hi_id, badge_id]);

                let adopted = adopt_component_view(
                    &v1.plan,
                    &v2.plan,
                    card_v1,
                    card_v2,
                    &view1,
                    &nested1,
                    &remap1,
                    next_id,
                    &[],
                    SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
                    env,
                    place,
                    &pair_same_structure(&v1, &v2),
                )
                .expect("adopt deep 72-level multi-component sibling reorder");

                apply_ops_to_live_scene(&mut scene, &adopted.operations, "deep_72 adopt");
                assert_eq!(
                    live_scene_box_children(&scene, leaf_col_id),
                    vec![badge_id, hi_id],
                    "iterative traversal must reconcile sibling order past depth 64 in multi-component trees"
                );
            })
            .expect("spawn deep test thread")
            .join()
            .expect("deep test thread panicked");
    }

    #[test]
    fn adopt_session_preserves_page_wide_allocation_order_across_overlay_in_live_scene() {
        // Round-3 Finding 1: On a shared empty-surface page with Home + `presentation="none"`
        // Detail overlay, Detail adding a static element (Step 3) while Home recreates an
        // unpaired visible `if` arm (Step 4) must queue ALL page-wide Step 3 batches BEFORE
        // ANY page-wide Step 4 batch so live `Scene::validate_stream` never hits `IdNotAboveMark`.
        let src_v1 = r##"
routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  on opened
    open_home
  action open_home
    nav = push(nav, path("home"))
  action open_detail
    nav = push(nav, path("detail"))
  action close_detail
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=open_detail) presentation="cover"
      if e.name == "detail"
        Detail(close=close_detail) presentation="none"

component Home
  props
    go: action
  state show = true
  view
    column id="home_col"
      button id="go_btn" press=go
        text "Go" id="go_txt"
      if show
        text "HomeArmV1" id="arm_v1"

component Detail
  props
    close: action
  view
    column id="detail_col"
      button id="close_btn" press=close
        text "DetailBase" id="detail_base"
"##;
        let src_v2 = r##"
routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  on opened
    open_home
  action open_home
    nav = push(nav, path("home"))
  action open_detail
    nav = push(nav, path("detail"))
  action close_detail
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=open_detail) presentation="cover"
      if e.name == "detail"
        Detail(close=close_detail) presentation="none"

component Home
  props
    go: action
  state show = true
  view
    column id="home_col"
      button id="go_btn" press=go
        text "Go" id="go_txt"
      if show
        text "HomeArmV2" id="arm_v2"

component Detail
  props
    close: action
  view
    column id="detail_col"
      button id="close_btn" press=close
        text "DetailBase" id="detail_base"
      text "DetailAdded" id="detail_added"
"##;

        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");

        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open v1");
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let home_page = session.presented(0).expect("home page").presentation;

        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        let init_ops = drain_round(&mut session, home_page);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "overlay_page_order home init");
        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["Go".to_owned(), "HomeArmV1".to_owned()]
        );

        // Push `presentation="none"` Detail overlay onto Home's shared page.
        let go_btn_id = live_id_by_authored(&session, &v1.names, home_page, "Home", "go_btn");
        session
            .delivery()
            .unwrap()
            .scene_press(home_page, PressTarget::Created(go_btn_id), &[], 300)
            .unwrap();
        assert_eq!(session.presented_count(), 2, "Home + presentation=none Detail overlay share Home's page");
        let detail_pres = session.presented(1).expect("detail overlay").presentation;
        session.write_phase(detail_pres, Phase::Entering).expect("detail entering");
        let overlay_ops = drain_round(&mut session, home_page);
        apply_ops_to_live_scene(&mut live_scene, &overlay_ops, "overlay_page_order detail init");
        session.write_phase(detail_pres, Phase::Idle).expect("detail idle");

        // Pair Home's `home_col`/`go_btn`/`go_txt` and Detail's `detail_col`/`close_btn`/`detail_base`,
        // leaving Home's `arm_v1`/`arm_v2` unpaired (Step 4 creates `arm_v2` on Home) while
        // Detail adds `detail_added` (Step 3 creates `detail_added` on Detail).
        let pairs = vec![
            (key_by_id(&v1, "Home", "home_col"), key_by_id(&v2, "Home", "home_col")),
            (key_by_id(&v1, "Home", "go_btn"), key_by_id(&v2, "Home", "go_btn")),
            (key_by_id(&v1, "Home", "go_txt"), key_by_id(&v2, "Home", "go_txt")),
            (key_by_id(&v1, "Detail", "detail_col"), key_by_id(&v2, "Detail", "detail_col")),
            (key_by_id(&v1, "Detail", "close_btn"), key_by_id(&v2, "Detail", "close_btn")),
            (key_by_id(&v1, "Detail", "detail_base"), key_by_id(&v2, "Detail", "detail_base")),
        ];
        let writes = session.adopt(v2.plan, &pairs).expect("adopt with overlay");

        // Verify BOTH Detail's Step-3 static text AND Home's Step-4 recreated `if` arm were
        // created, with strictly ascending Create IDs across the shared page!
        let mut last_create_id = 0u64;
        for w in &writes {
            if let Write::Create { id, .. } = *w {
                assert!(
                    id > last_create_id,
                    "returned writes broke monotonic Create order: {id} <= {last_create_id}"
                );
                last_create_id = id;
            }
        }
        let detail_added_pos = writes
            .iter()
            .position(|w| matches!(w, Write::SetId { value: CommandValue::Text(t), .. } if t == "DetailAdded"))
            .expect("Step 3 must create DetailAdded");
        let home_arm_pos = writes
            .iter()
            .position(|w| matches!(w, Write::SetId { value: CommandValue::Text(t), .. } if t == "HomeArmV2"))
            .expect("Step 4 must recreate HomeArmV2");
        assert!(
            detail_added_pos < home_arm_pos,
            "page-wide Step 3 DetailAdded ({detail_added_pos}) must precede Step 4 HomeArmV2 ({home_arm_pos})"
        );

        let adopt_ops = drain_round(&mut session, home_page);
        apply_ops_to_live_scene(&mut live_scene, &adopt_ops, "overlay_page_order adopt");
        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["DetailBase".to_owned(), "DetailAdded".to_owned()]
        );

        // Pop Detail overlay to wake Home and confirm Home renders `"HomeArmV2"` cleanly!
        let close_btn_id = live_id_by_authored(&session, &v2.names, detail_pres, "Detail", "close_btn");
        session
            .delivery()
            .unwrap()
            .scene_press(home_page, PressTarget::Created(close_btn_id), &[], 400)
            .unwrap();
        session.write_phase(detail_pres, Phase::Exiting).expect("detail exiting");
        session.left(detail_pres).expect("detail left");
        let pop_ops = drain_round(&mut session, home_page);
        apply_ops_to_live_scene(&mut live_scene, &pop_ops, "overlay_page_order pop detail");
        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["Go".to_owned(), "HomeArmV2".to_owned()]
        );
    }

    #[test]
    fn adopt_component_view_drops_deleted_descendant_inside_moved_subtree_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-3 Finding 2: Moving `kept_col` out of dropped `wrapper` while deleting
        // `del_txt` (and removing a `BoxFilter` on `kept_inner`) must keep `del_txt`'s
        // and the filter's drops (stratified into a post-drop batch so `Scene::validate_stream`
        // never triggers `DropInsideDrop` AND deleted descendants are actually removed!).
        let header = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"
"##;
        let src_v1 = format!(
            r##"{header}
component Card
  view
    column id="root_col"
      column id="wrapper"
        column id="kept_col"
          text "Delete" id="del_txt"
          box id="kept_inner" width=40 height=20 filter="blur(4px)"
            text "Keep" id="keep_txt"
"##
        );
        let src_v2 = format!(
            r##"{header}
component Card
  view
    column id="root_col"
      column id="kept_col"
        box id="kept_inner" width=40 height=20
          text "Keep" id="keep_txt"
"##
        );

        let v1 = build_empty(&src_v1, "opened");
        let v2 = build_empty(&src_v2, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_v1 = component_by_name(&v1.plan, "Card");
        let card_v2 = component_by_name(&v2.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card_v1, &[], &[], env.clone(), place).expect("v1");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "moved_subtree_drop init");
        assert_eq!(live_scene.collect_subtree_text(0), vec!["Delete".to_owned(), "Keep".to_owned()]);

        let next_id = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let remap1 = IdRemap::identity();
        let root_id = component_view_element_engine_ids(&v1, "Card", "root_col", &view1, &remap1)[0];
        let kept_col_id = component_view_element_engine_ids(&v1, "Card", "kept_col", &view1, &remap1)[0];
        let kept_inner_id = component_view_element_engine_ids(&v1, "Card", "kept_inner", &view1, &remap1)[0];
        let keep_txt_ids = component_view_element_engine_ids(&v1, "Card", "keep_txt", &view1, &remap1);

        let pairs = vec![
            (key_by_id(&v1, "Card", "root_col"), key_by_id(&v2, "Card", "root_col")),
            (key_by_id(&v1, "Card", "kept_col"), key_by_id(&v2, "Card", "kept_col")),
            (key_by_id(&v1, "Card", "kept_inner"), key_by_id(&v2, "Card", "kept_inner")),
            (key_by_id(&v1, "Card", "keep_txt"), key_by_id(&v2, "Card", "keep_txt")),
        ];
        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card_v1,
            card_v2,
            &view1,
            &nested1,
            &remap1,
            next_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs,
        )
        .expect("adopt unwrap with deleted descendant + dropped filter");

        apply_ops_to_live_scene(&mut live_scene, &adopted.operations, "moved_subtree_drop adopt");
        assert_eq!(
            component_view_element_engine_ids(&v2, "Card", "keep_txt", &adopted.view, &adopted.remap),
            keep_txt_ids
        );
        assert_eq!(live_scene_box_children(&live_scene, root_id), vec![kept_col_id]);
        assert_eq!(live_scene_box_children(&live_scene, kept_col_id), vec![kept_inner_id]);
        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["Keep".to_owned()],
            "deleted child inside moved-out subtree MUST be dropped from live Scene, not leaked!"
        );
    }

    #[test]
    fn adopt_component_view_hiding_enclosing_if_skips_unpaired_placed_child_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-3 Finding 3: Hiding `if show` (which holds a paired `column` containing an
        // unpaired placed `Badge`) under `ReevaluateAtRest` must NOT treat `Badge` as mounted
        // when its enclosing arm / holder was skipped!
        let make_src = |show: bool| {
            format!(
                r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Badge
  view
    text "InsideBadge" id="badge_txt"

component Card
  state show = {show}
  view
    column id="root_col"
      if show
        column id="arm_col"
          Badge
"##
            )
        };

        let v1 = build_empty(&make_src(true), "opened");
        let v2 = build_empty(&make_src(false), "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_v1 = component_by_name(&v1.plan, "Card");
        let card_v2 = component_by_name(&v2.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card_v1, &[], &[], env.clone(), place).expect("v1");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "hiding_enclosing_if init");
        assert_eq!(live_scene.collect_subtree_text(0), vec!["InsideBadge".to_owned()]);
        let next_id = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;

        // Pair `root_col` and `arm_col` while leaving `Badge`'s elements UNPAIRED.
        let pairs = vec![
            (key_by_id(&v1, "Card", "root_col"), key_by_id(&v2, "Card", "root_col")),
            (key_by_id(&v1, "Card", "arm_col"), key_by_id(&v2, "Card", "arm_col")),
        ];
        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card_v1,
            card_v2,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs,
        )
        .expect("adopt hiding enclosing if arm holding unpaired Badge");

        apply_ops_to_live_scene(&mut live_scene, &adopted.operations, "hiding_enclosing_if adopt");
        assert!(adopted.nested.is_empty());
        assert!(live_scene.collect_subtree_text(0).is_empty());
        assert!(
            !decode_full_nxcb(&adopted.operations)
                .iter()
                .any(|op| matches!(op, FullNxcbOp::Create { .. })),
            "hiding enclosing arm must emit zero transient Create ops"
        );
    }

    #[test]
    fn adopt_component_view_preserve_live_for_row_added_slot_uses_adopted_item_and_index() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-3 Finding 4: Under `PreserveLive`, updating a keyed `for` row's item value
        // AND reordering its index while adding new state slots (`derived = prefix`,
        // `derived_idx = idx`) must initialize those new slots from the adopted `(item, index)`
        // while preserving existing live slots (`taps`).
        let header = r##"
shape RowEntry
  id: string
  label: string

routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card(items=[]) presentation="cover"
"##;
        let src_v1 = format!(
            r##"{header}
component Badge
  props
    prefix: string
    idx: number
  state taps = 1
  view
    column id="badge_col"
      text `${{prefix}}` id="prefix_txt"

component Card
  props
    items: RowEntry[]
  view
    column id="root_col"
      for item, idx in items key=item.id
        Badge(prefix=item.label, idx=idx)
"##
        );
        let src_v2 = format!(
            r##"{header}
component Badge
  props
    prefix: string
    idx: number
  state taps = 1
  state derived = prefix
  state derived_idx = idx
  view
    column id="badge_col"
      text `${{prefix}}` id="prefix_txt"
      text `${{derived}}` id="derived_txt"
      text `${{derived_idx}}` id="derived_idx_txt"

component Card
  props
    items: RowEntry[]
  view
    column id="root_col"
      for item, idx in items key=item.id
        Badge(prefix=item.label, idx=idx)
"##
        );

        let v1 = build_empty(&src_v1, "opened");
        let v2 = build_empty(&src_v2, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_v1 = component_by_name(&v1.plan, "Card");
        let card_v2 = component_by_name(&v2.plan, "Card");

        let make_row = |id: &str, label: &str| {
            Value::Record(vec![Value::Text(id.to_owned()), Value::Text(label.to_owned())])
        };
        let items_v1 = Value::List(vec![make_row("a", "old"), make_row("b", "beta")]);
        // Reorder `"b"` before `"a"` AND change `"a"`'s label `"old"` -> `"new"`!
        let items_v2 = Value::List(vec![make_row("b", "beta"), make_row("a", "new")]);

        let (view1, mut nested1, init_writes) = nux_machine::component_view(
            &v1.plan,
            card_v1,
            &[(0, items_v1)],
            &[],
            env.clone(),
            place,
        )
        .expect("v1");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "for_row_added_slot init");

        // Mutate live `taps = 7` on row `"a"` (index 0 in nested1).
        assert_eq!(nested1.len(), 2);
        nested1[0].state.slots[0] = Value::Number(Number::saturate(7.0));
        let next_id = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let pairs = vec![
            (key_by_id(&v1, "Card", "root_col"), key_by_id(&v2, "Card", "root_col")),
            (key_by_id(&v1, "Badge", "badge_col"), key_by_id(&v2, "Badge", "badge_col")),
            (key_by_id(&v1, "Badge", "prefix_txt"), key_by_id(&v2, "Badge", "prefix_txt")),
        ];

        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card_v1,
            card_v2,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next_id,
            &[(0, items_v2)],
            SlotAdoptionPolicy::PreserveLive,
            env,
            place,
            &pairs,
        )
        .expect("PreserveLive for-row adopt with item update + index reorder");

        apply_ops_to_live_scene(&mut live_scene, &adopted.operations, "for_row_added_slot adopt");
        let row_a = adopted
            .nested
            .iter()
            .find(|n| matches!(&n.step.key, nux_machine::Key::Row(Value::Text(k)) if k == "a"))
            .expect("row `a` must survive");
        assert_eq!(
            row_a.state.slots[0],
            Value::Number(Number::saturate(7.0)),
            "existing live slot `taps` on row `a` must be preserved"
        );
        assert_eq!(row_a.state.props[0], Value::Text("new".to_owned()));
        assert_eq!(row_a.state.props[1], Value::Number(Number::saturate(1.0)));
        assert_eq!(
            row_a.state.slots[1],
            Value::Text("new".to_owned()),
            "newly added slot `derived = prefix` must see adopted item `new`, not `old`"
        );
        assert_eq!(
            row_a.state.slots[2],
            Value::Number(Number::saturate(1.0)),
            "newly added slot `derived_idx = idx` must see adopted reordered index 1, not 0"
        );
        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["beta", "beta", "0", "new", "new", "1"]
        );
    }

    #[test]
    fn adopt_component_view_retains_shared_transition_defs_across_hide_show_cycles_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-3 Finding 5: Repeated hide -> show cycles on a transitioned element must retain
        // its parentless `shared_defs` (interpolator) ID instead of leaking fresh parentless
        // definitions (`9, 16, 23, ...`) on every cycle!
        let make_src = |show: bool| {
            format!(
                r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state show = {show}
  state active = false
  view
    column id="root_col"
      if show
        box id="tbox" width=40 height=20 background-color=(active ? "#224466" : "#112233") transition="background-color 200ms ease"
"##
            )
        };

        let v_show = build_empty(&make_src(true), "opened");
        let v_hide = build_empty(&make_src(false), "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_show = component_by_name(&v_show.plan, "Card");
        let card_hide = component_by_name(&v_hide.plan, "Card");

        let (mut cur_view, mut cur_nested, init_writes) =
            nux_machine::component_view(&v_show.plan, card_show, &[], &[], env.clone(), place).expect("v_show");
        assert!(
            !cur_view.shared_defs.is_empty(),
            "transitioned box must register at least one parentless shared_def"
        );
        let orig_shared_ids: Vec<u64> = cur_view.shared_defs.iter().map(|&(_, id)| id).collect();

        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "shared_def_cycle init");

        let mut cur_remap = IdRemap::identity();
        let mut cur_next = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let pairs_sh = pair_same_structure(&v_show, &v_hide);
        let pairs_hs = pair_same_structure(&v_hide, &v_show);

        for cycle in 0..3 {
            // Hide (show -> false): shared_defs must STILL be retained!
            let hidden = adopt_component_view(
                &v_show.plan,
                &v_hide.plan,
                card_show,
                card_hide,
                &cur_view,
                &cur_nested,
                &cur_remap,
                cur_next,
                &[],
                SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
                env.clone(),
                place,
                &pairs_sh,
            )
            .expect("hide cycle");
            apply_ops_to_live_scene(&mut live_scene, &hidden.operations, "shared_def_cycle hide");
            let hidden_engine_shared: Vec<u64> = hidden
                .view
                .shared_defs
                .iter()
                .map(|&(_, m)| hidden.remap.to_engine(m))
                .collect();
            assert_eq!(
                hidden_engine_shared, orig_shared_ids,
                "cycle {cycle}: hiding arm dropped shared_defs instead of retaining {orig_shared_ids:?}"
            );

            // Show again (false -> true): must emit ZERO parentless Creates and keep exact IDs!
            let shown = adopt_component_view(
                &v_hide.plan,
                &v_show.plan,
                card_hide,
                card_show,
                &hidden.view,
                &hidden.nested,
                &hidden.remap,
                hidden.next_engine_id,
                &[],
                SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
                env.clone(),
                place,
                &pairs_hs,
            )
            .expect("show cycle");
            apply_ops_to_live_scene(&mut live_scene, &shown.operations, "shared_def_cycle show");
            let parentless_creates: Vec<u64> = decode_full_nxcb(&shown.operations)
                .into_iter()
                .filter_map(|op| match op {
                    FullNxcbOp::Create { id, parent: None, .. } => Some(id),
                    _ => None,
                })
                .collect();
            assert!(
                parentless_creates.is_empty(),
                "cycle {cycle}: re-showing transitioned arm leaked parentless shared_def Creates: {parentless_creates:?}"
            );
            let shown_engine_shared: Vec<u64> = shown
                .view
                .shared_defs
                .iter()
                .map(|&(_, m)| shown.remap.to_engine(m))
                .collect();
            assert_eq!(shown_engine_shared, orig_shared_ids);

            cur_view = shown.view;
            cur_nested = shown.nested;
            cur_remap = shown.remap;
            cur_next = shown.next_engine_id;
        }
    }

    #[test]
    fn adopt_component_view_refuses_invalid_nested_parent_order() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-3 Finding 9: Self-parenting (`parent == Some(idx)`) and forward-parenting
        // (`parent > Some(idx)`) nested slices must be refused immediately instead of looping.
        let src = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Badge
  view
    text "B" id="b"

component Card
  view
    column id="root_col"
      Badge
      Badge
"##;
        let v1 = build_empty(src, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card = component_by_name(&v1.plan, "Card");
        let (view1, nested1, _) =
            nux_machine::component_view(&v1.plan, card, &[], &[], env.clone(), place).expect("v1");
        assert_eq!(nested1.len(), 2);

        for bad_parent in [Some(0u32), Some(1u32), Some(99u32)] {
            let mut bad_nested = nested1.clone();
            bad_nested[0].parent = bad_parent;
            let err = adopt_component_view(
                &v1.plan,
                &v1.plan,
                card,
                card,
                &view1,
                &bad_nested,
                &IdRemap::identity(),
                100,
                &[],
                SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
                env.clone(),
                place,
                &[],
            )
            .expect_err("must refuse invalid nested parent index");
            assert!(
                matches!(err, AdoptRefused::MachineRejected(_)),
                "bad_parent={bad_parent:?}: expected MachineRejected, got {err:?}"
            );
        }
    }

    #[test]
    fn adopt_component_view_drops_live_descendant_of_hidden_transparent_keep_if_wrapper_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};
        use primer_plan::Number;

        // Round-4 Finding P1 #2: `keep if shown` containing a transparent `Wrapper`
        // (zero own elements) whose body is a placed `Badge` must drop `Badge`'s live
        // engine elements when `shown` flips `true -> false`, remain quiet while hidden,
        // and remount cleanly (preserving `Badge`'s live state under `PreserveLive`)
        // when `shown` flips back to `true`.
        let src = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card(shown=true) presentation="cover"

component Badge
  state taps = 0
  view
    text "BadgeLive" id="badge_txt"

component Wrapper
  view
    Badge

component Card
  props
    shown: boolean
  view
    column id="root_col"
      keep if shown
        Wrapper
"##;

        let v = build_empty(src, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card = component_by_name(&v.plan, "Card");

        let (view1, mut nested1, init_writes) =
            nux_machine::component_view(&v.plan, card, &[(0, Value::Bool(true))], &[], env.clone(), place)
                .expect("v_show");
        // Mutate Badge's live `taps` slot to verify `keep if` state preservation across hide/show.
        assert_eq!(nested1.len(), 2);
        nested1[1].state.slots[0] = Value::Number(Number::saturate(5.0));

        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut scene, &init_ops, "transparent keep-if init");
        assert_eq!(scene.collect_subtree_text(0), vec!["BadgeLive".to_owned()]);
        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;

        let pairs = pair_same_structure(&v, &v);

        // 1. Hide `keep if shown` (`shown: true -> false`) under PreserveLive with updated prop.
        let hidden = adopt_component_view(
            &v.plan,
            &v.plan,
            card,
            card,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[(0, Value::Bool(false))],
            SlotAdoptionPolicy::PreserveLive,
            env.clone(),
            place,
            &pairs,
        )
        .expect("hide transparent keep-if wrapper");
        apply_ops_to_live_scene(&mut scene, &hidden.operations, "transparent keep-if hide");
        assert!(
            scene.collect_subtree_text(0).is_empty(),
            "Badge under hidden transparent keep-if Wrapper must be dropped from live Scene, found: {:?}",
            scene.collect_subtree_text(0)
        );
        assert_eq!(hidden.view.showing[0], None);
        assert_eq!(hidden.nested.len(), 2);
        assert_eq!(hidden.nested[0].state.made_with, None);
        assert_eq!(hidden.nested[1].state.made_with, None);
        assert_eq!(hidden.nested[1].state.slots[0], Value::Number(Number::saturate(5.0)));

        // 2. Re-adopt while still hidden (`false -> false`): zero Creates or Drops.
        let still_hidden = adopt_component_view(
            &v.plan,
            &v.plan,
            card,
            card,
            &hidden.view,
            &hidden.nested,
            &hidden.remap,
            hidden.next_engine_id,
            &[(0, Value::Bool(false))],
            SlotAdoptionPolicy::PreserveLive,
            env.clone(),
            place,
            &pairs,
        )
        .expect("no-op adopt while transparent keep-if hidden");
        let ops_noop = decode_full_nxcb(&still_hidden.operations);
        assert!(
            !ops_noop
                .iter()
                .any(|op| matches!(op, FullNxcbOp::Create { .. } | FullNxcbOp::Drop { .. })),
            "still-hidden transparent keep-if wrapper must emit zero Creates/Drops: {ops_noop:?}"
        );

        // 3. Re-show (`false -> true`): Badge remounts cleanly in live Scene and keeps `taps = 5`.
        let reshown = adopt_component_view(
            &v.plan,
            &v.plan,
            card,
            card,
            &still_hidden.view,
            &still_hidden.nested,
            &still_hidden.remap,
            still_hidden.next_engine_id,
            &[(0, Value::Bool(true))],
            SlotAdoptionPolicy::PreserveLive,
            env,
            place,
            &pairs,
        )
        .expect("re-show transparent keep-if wrapper");
        apply_ops_to_live_scene(&mut scene, &reshown.operations, "transparent keep-if reshow");
        assert_eq!(scene.collect_subtree_text(0), vec!["BadgeLive".to_owned()]);
        assert_eq!(reshown.view.showing[0], Some(0));
        assert!(reshown.nested[1].state.made_with.is_some());
        assert_eq!(reshown.nested[1].state.slots[0], Value::Number(Number::saturate(5.0)));
    }

    #[test]
    fn adopt_component_view_skips_inner_inline_arm_under_hiding_outer_if_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-4 Finding P2 #1: When an outer `if outer` becomes false while an
        // inner `if inner` stays true (with an unpaired inner container and a paired
        // text beneath it), the inner arm must be skipped rather than failing with
        // `MachineRejected("new element parent unresolved")`.
        let make_src = |outer: bool| {
            format!(
                r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state outer = {outer}
  state inner = true
  view
    column id="root_col"
      if outer
        column id="outer_col"
          if inner
            column id="inner_col"
              text "NestedPaired" id="nested_txt"
"##
            )
        };

        for pair_outer_col in [false, true] {
            let v_open = build_empty(&make_src(true), "opened");
            let v_closed = build_empty(&make_src(false), "opened");
            let env = nux_machine::Environment::default();
            let place = nux_machine::Place::default();
            let card_open = component_by_name(&v_open.plan, "Card");
            let card_closed = component_by_name(&v_closed.plan, "Card");

            let (view1, nested1, init_writes) =
                nux_machine::component_view(&v_open.plan, card_open, &[], &[], env.clone(), place).expect("v_open");
            let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
            let mut scene = nux_engine::Scene::with_size(400.0, 800.0);
            apply_ops_to_live_scene(&mut scene, &init_ops, "nested inline init");
            assert_eq!(scene.collect_subtree_text(0), vec!["NestedPaired".to_owned()]);
            let next1 = init_writes
                .iter()
                .filter_map(|w| match w {
                    Write::Create { id, .. } => Some(*id),
                    _ => None,
                })
                .max()
                .unwrap_or(0)
                + 1;

            // Pair `root_col` and `nested_txt` (and optionally `outer_col`), leaving `inner_col` unpaired.
            let mut pairs = vec![
                (
                    key_by_id(&v_open, "Card", "root_col"),
                    key_by_id(&v_closed, "Card", "root_col"),
                ),
                (
                    key_by_id(&v_open, "Card", "nested_txt"),
                    key_by_id(&v_closed, "Card", "nested_txt"),
                ),
            ];
            if pair_outer_col {
                pairs.push((
                    key_by_id(&v_open, "Card", "outer_col"),
                    key_by_id(&v_closed, "Card", "outer_col"),
                ));
            }

            let adopted = adopt_component_view(
                &v_open.plan,
                &v_closed.plan,
                card_open,
                card_closed,
                &view1,
                &nested1,
                &IdRemap::identity(),
                next1,
                &[],
                SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
                env,
                place,
                &pairs,
            )
            .unwrap_or_else(|e| panic!("pair_outer_col={pair_outer_col}: hiding outer if must not fail: {e:?}"));
            apply_ops_to_live_scene(&mut scene, &adopted.operations, "nested inline hide outer");
            assert!(
                scene.collect_subtree_text(0).is_empty(),
                "pair_outer_col={pair_outer_col}: hidden nested text must be removed from live Scene"
            );
            assert_eq!(adopted.view.showing[0], None);
            assert_eq!(adopted.view.showing[1], None);
        }
    }

    #[test]
    fn adopt_component_view_preserves_exit_animation_when_hiding_placed_component_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-4 Finding P2 #2: Hiding `if shown` containing a placed component
        // (directly OR via a transparent `Wrapper`) whose root declares
        // `-primer-exit-animation` must emit `Command::Drop { exit: Some(def_id) }`
        // matching reactive follow instead of dropping immediately with `exit: None`.
        let make_src = |shown: bool, through_wrapper: bool| {
            let body = if through_wrapper {
                "        Wrapper"
            } else {
                "        ExitingCard"
            };
            format!(
                r##"
routes nav
  card "/"

event client opened()

keyframes fade_out
  0% opacity=1
  100% opacity=0

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Host presentation="cover"

component ExitingCard
  view
    box id="exiting_box" width=40 height=20 -primer-exit-animation="fade_out 200ms linear"
      text "Bye" id="bye_txt"

component Wrapper
  view
    ExitingCard

component Host
  state shown = {shown}
  view
    column id="root_col"
      if shown
{body}
"##
            )
        };

        for through_wrapper in [false, true] {
            let v_show = build_empty(&make_src(true, through_wrapper), "opened");
            let v_hide = build_empty(&make_src(false, through_wrapper), "opened");
            let env = nux_machine::Environment::default();
            let place = nux_machine::Place::default();
            let host_show = component_by_name(&v_show.plan, "Host");
            let host_hide = component_by_name(&v_hide.plan, "Host");

            let (view1, nested1, init_writes) =
                nux_machine::component_view(&v_show.plan, host_show, &[], &[], env.clone(), place).expect("v_show");
            assert!(
                !view1.exit_defs.is_empty(),
                "through_wrapper={through_wrapper}: initial view must cache ExitingCard exit_def"
            );
            let exit_def_id = view1.exit_defs[0].1;

            let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
            let mut scene = nux_engine::Scene::with_size(400.0, 800.0);
            apply_ops_to_live_scene(&mut scene, &init_ops, "placed exit init");
            assert_eq!(scene.collect_subtree_text(0), vec!["Bye".to_owned()]);
            let next1 = init_writes
                .iter()
                .filter_map(|w| match w {
                    Write::Create { id, .. } => Some(*id),
                    _ => None,
                })
                .max()
                .unwrap_or(0)
                + 1;

            let hidden = adopt_component_view(
                &v_show.plan,
                &v_hide.plan,
                host_show,
                host_hide,
                &view1,
                &nested1,
                &IdRemap::identity(),
                next1,
                &[],
                SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
                env,
                place,
                &pair_same_structure(&v_show, &v_hide),
            )
            .expect("hide placed exiting component");

            let ops = decode_full_nxcb(&hidden.operations);
            assert!(
                ops.iter()
                    .any(|op| matches!(op, FullNxcbOp::Drop { exit_def: Some(def), .. } if *def == exit_def_id)),
                "through_wrapper={through_wrapper}: hiding placed ExitingCard must emit Drop with cached exit_def={exit_def_id}, got: {ops:?}"
            );
            apply_ops_to_live_scene(&mut scene, &hidden.operations, "placed exit hide");
            // While exiting (t=0), the exiting element is still alive playing its exit animation;
            // advancing past 200ms finishes the exit animation and removes it cleanly.
            assert_eq!(scene.collect_subtree_text(0), vec!["Bye".to_owned()]);
            scene.advance(0.35);
            assert!(
                scene.collect_subtree_text(0).is_empty(),
                "through_wrapper={through_wrapper}: exiting placed component must finish and drop after 350ms"
            );
        }
    }

    #[test]
    fn adopt_component_view_prepending_keyed_for_rows_succeeds_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};
        use primer_plan::Number;

        // Round-4 Finding P1 #1: Prepending a new row to a keyed `for` list
        // (`[a, b]` -> `[c, a, b]`) must compact intermediate migrated row indices
        // (`0..migrated_count`) so `settle_tree` validates while still initializing
        // newly added `PreserveLive` row slots from each row's true adopted `(item, index)`.
        let make_src = |with_derived_slot: bool| {
            let derived_decl = if with_derived_slot {
                "\n  state derived_idx = idx"
            } else {
                ""
            };
            format!(
                r##"
routes nav
  card "/"

event client opened()

shape RowEntry
  k: string
  label: string

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card(rows=[]) presentation="cover"

component RowBadge
  props
    label: string
    idx: number
  state taps = 0{derived_decl}
  view
    text `${{label}}` id="row_lbl"

component Card
  props
    rows: RowEntry[]
  view
    column id="root_col"
      for row, i in rows key=row.k
        RowBadge(label=row.label, idx=i)
"##
            )
        };

        let make_row = |k: &str, label: &str| {
            Value::Record(vec![Value::Text(k.to_owned()), Value::Text(label.to_owned())])
        };
        let rows_ab = Value::List(vec![make_row("a", "A"), make_row("b", "B")]);
        let rows_cab = Value::List(vec![make_row("c", "C"), make_row("a", "A"), make_row("b", "B")]);

        // Case A: ReevaluateAtRest with unchanged plan prepending `[a, b]` -> `[c, a, b]`.
        let v_base = build_empty(&make_src(false), "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_base = component_by_name(&v_base.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v_base.plan, card_base, &[(0, rows_ab)], &[], env.clone(), place)
                .expect("v_ab");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut scene, &init_ops, "for prepend init");
        assert_eq!(scene.collect_subtree_text(0), vec!["A".to_owned(), "B".to_owned()]);
        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;

        let prepended = adopt_component_view(
            &v_base.plan,
            &v_base.plan,
            card_base,
            card_base,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[(0, rows_cab)],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &pair_same_structure(&v_base, &v_base),
        )
        .expect("prepend [c, a, b] must succeed");
        apply_ops_to_live_scene(&mut scene, &prepended.operations, "for prepend apply");
        assert_eq!(
            scene.collect_subtree_text(0),
            vec!["C".to_owned(), "A".to_owned(), "B".to_owned()]
        );
        assert_eq!(prepended.nested.len(), 3);
        assert_eq!(prepended.nested[0].state.item.as_ref().map(|r| r.index), Some(0));
        assert_eq!(prepended.nested[1].state.item.as_ref().map(|r| r.index), Some(1));
        assert_eq!(prepended.nested[2].state.item.as_ref().map(|r| r.index), Some(2));

        // Case B: PreserveLive prepending `[a, b]` -> `[c, a, b]` via prop while adding
        // `state derived_idx = idx` on `RowBadge` and preserving live mutated `taps`.
        let v_derived = build_empty(&make_src(true), "opened");
        let card_derived = component_by_name(&v_derived.plan, "Card");
        let mut live_nested = nested1.clone();
        live_nested[0].state.slots[0] = Value::Number(Number::saturate(11.0)); // row "a" taps
        live_nested[1].state.slots[0] = Value::Number(Number::saturate(22.0)); // row "b" taps
        let mut scene_live = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut scene_live, &init_ops, "for prepend live init");

        let new_rows_val = Value::List(vec![
            make_row("c", "C"),
            make_row("a", "A-new"),
            make_row("b", "B-new"),
        ]);
        let prepended_live = adopt_component_view(
            &v_base.plan,
            &v_derived.plan,
            card_base,
            card_derived,
            &view1,
            &live_nested,
            &IdRemap::identity(),
            next1,
            &[(0, new_rows_val)],
            SlotAdoptionPolicy::PreserveLive,
            env,
            place,
            &pair_same_structure(&v_base, &v_derived),
        )
        .expect("PreserveLive prepend [c, a, b] with added derived slot must succeed");
        apply_ops_to_live_scene(&mut scene_live, &prepended_live.operations, "for prepend live apply");
        assert_eq!(
            scene_live.collect_subtree_text(0),
            vec!["C".to_owned(), "A-new".to_owned(), "B-new".to_owned()]
        );
        assert_eq!(prepended_live.nested.len(), 3);
        // Row "c" (idx 0, brand new): taps=0, derived_idx=0.
        assert_eq!(
            prepended_live.nested[0].state.slots,
            vec![Value::Number(Number::saturate(0.0)), Value::Number(Number::saturate(0.0))]
        );
        // Row "a" (idx 1, kept): taps=11 preserved, derived_idx=1 from adopted index!
        assert_eq!(
            prepended_live.nested[1].state.slots,
            vec![Value::Number(Number::saturate(11.0)), Value::Number(Number::saturate(1.0))]
        );
        // Row "b" (idx 2, kept): taps=22 preserved, derived_idx=2 from adopted index!
        assert_eq!(
            prepended_live.nested[2].state.slots,
            vec![Value::Number(Number::saturate(22.0)), Value::Number(Number::saturate(2.0))]
        );
    }

    #[test]
    fn adopt_component_view_rejects_duplicate_for_keys_atomically() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-4 Finding P2 #3: Updating a keyed `for` list from `[a, b]` to `[a, a]`
        // must fail atomically with `Err(AdoptRefused::MachineRejected(_))` instead of
        // silently admitting duplicate keys into nested state.
        let src = r##"
routes nav
  card "/"

event client opened()

shape RowEntry
  k: string
  label: string

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card(rows=[]) presentation="cover"

component RowBadge
  props
    label: string
  view
    text `${label}` id="row_lbl"

component Card
  props
    rows: RowEntry[]
  view
    column id="root_col"
      for row in rows key=row.k
        RowBadge(label=row.label)
"##;

        let make_row = |k: &str, label: &str| {
            Value::Record(vec![Value::Text(k.to_owned()), Value::Text(label.to_owned())])
        };
        let rows_ab = Value::List(vec![make_row("a", "A"), make_row("b", "B")]);
        let rows_aa = Value::List(vec![make_row("a", "A1"), make_row("a", "A2")]);

        let v = build_empty(src, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card = component_by_name(&v.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v.plan, card, &[(0, rows_ab)], &[], env.clone(), place).expect("v_ab");
        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;

        let err = adopt_component_view(
            &v.plan,
            &v.plan,
            card,
            card,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[(0, rows_aa)],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pair_same_structure(&v, &v),
        )
        .expect_err("duplicate for keys [a, a] must be rejected atomically");
        assert!(
            matches!(err, AdoptRefused::MachineRejected(_)),
            "expected MachineRejected for duplicate row keys, got: {err:?}"
        );
    }

    #[test]
    fn adopt_session_resolves_updated_route_props_preserving_live_nested_state() {
        // Round-5 Finding P1 #1: When `Session::adopt` changes both a route's supplied prop
        // (`Card(title="Old")` -> `Card(title="New")`) and an `if` condition depending on it
        // (`if title == "Old"` -> `if title == "New"`), Step 3 must evaluate visibility using the
        // updated route props rather than stale old route props, preserving the live nested
        // component's state and engine identity!
        let make_src = |title: &str| {
            format!(
                r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card(title="{title}") presentation="cover"

component Counter
  state count = 0
  action inc
    count = count + 1
  view
    column id="cnt_col"
      button id="inc_btn" press=inc
        text `${{count}}` id="cnt_txt"

component Card
  props
    title: string
  view
    column id="card_col"
      text `${{title}}` id="title_txt"
      if title == "{title}"
        Counter
"##
            )
        };

        let v1 = build_empty(&make_src("Old"), "opened");
        let v2 = build_empty(&make_src("New"), "opened");

        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open v1");
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let card_page = session.presented(0).expect("card page").presentation;

        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        let init_ops = drain_round(&mut session, card_page);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "route_prop_adopt init");
        assert_eq!(live_scene.collect_subtree_text(0), vec!["Old".to_owned(), "0".to_owned()]);

        let counter_btn_id = |sess: &Session, built: &Built| -> u64 {
            let comp = component_by_name(&built.plan, "Counter");
            let obj = built.names.object(comp, "inc_btn").expect("inc_btn object");
            let (el, pos) = built.plan.made_object(comp, obj).expect("inc_btn made_object");
            let iv = sess.device().alive.view.of(Instance(card_page.instance)).expect("card view");
            let counter_node = iv
                .nested
                .first()
                .expect("Counter nested node");
            let before = built.plan.instance_place(el).expect("instance place");
            let base = counter_node.state.made_with.expect("Counter made_with");
            sess.live_object_id(card_page, base + before + u64::from(pos))
        };

        // Tap `inc_btn` twice so nested `Counter` has live state `count = 2`.
        let orig_inc_btn_id = counter_btn_id(&session, &v1);
        for (idx, ts) in [300i64, 400i64].into_iter().enumerate() {
            session
                .delivery()
                .unwrap()
                .scene_press(card_page, PressTarget::Created(orig_inc_btn_id), &[], ts)
                .unwrap();
            let tap_ops = drain_round(&mut session, card_page);
            apply_ops_to_live_scene(&mut live_scene, &tap_ops, &format!("route_prop_adopt tap {idx}"));
        }
        assert_eq!(live_scene.collect_subtree_text(0), vec!["Old".to_owned(), "2".to_owned()]);

        // Adopt v2 (changing both route prop `title="New"` and `if title == "New"`).
        let pairs = pair_same_structure(&v1, &v2);
        let writes = session.adopt(v2.plan.clone(), &pairs).expect("adopt updated route prop");
        assert!(
            !writes.iter().any(|w| matches!(w, Write::Create { .. } | Write::Drop { .. })),
            "Counter must stay mounted with ZERO Create/Drop ops when both route prop and branch update, got: {writes:?}"
        );

        let adopt_ops = drain_round(&mut session, card_page);
        apply_ops_to_live_scene(&mut live_scene, &adopt_ops, "route_prop_adopt apply");
        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["New".to_owned(), "2".to_owned()],
            "title must update to New while Counter preserves count=2"
        );

        let after_inc_btn_id = counter_btn_id(&session, &v2);
        assert_eq!(
            after_inc_btn_id, orig_inc_btn_id,
            "Counter's live engine ID must be preserved across route-prop adoption"
        );

        // Press once more to verify Counter remains interactive and advances 2 -> 3.
        session
            .delivery()
            .unwrap()
            .scene_press(card_page, PressTarget::Created(after_inc_btn_id), &[], 500)
            .unwrap();
        let tap3_ops = drain_round(&mut session, card_page);
        apply_ops_to_live_scene(&mut live_scene, &tap3_ops, "route_prop_adopt tap3");
        assert_eq!(live_scene.collect_subtree_text(0), vec!["New".to_owned(), "3".to_owned()]);
    }

    #[test]
    fn adopt_component_view_restores_animated_opacity_when_motion_removed_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-5 Finding P1 #2: Removing an active motion (e.g. a box opacity animation
        // currently mid-flight at 0.4) must restore the animated property to its fresh-install
        // default (1.0) rather than leaving the mid-flight value stuck after `Write::End`, while
        // still rescuing paired child elements!
        let src_v1 = r##"
routes nav
  card "/"

event client opened()

keyframes fade_out
  0% opacity=1
  100% opacity=0

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  view
    column id="root_col"
      box id="anim_box" width=80 height=40 animation="fade_out 1000ms linear"
        text "Child" id="child_txt"
"##;
        let src_v2 = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  view
    column id="root_col"
      box id="anim_box" width=80 height=40
        text "Child" id="child_txt"
"##;

        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card1 = component_by_name(&v1.plan, "Card");
        let card2 = component_by_name(&v2.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card1, &[], &[], env.clone(), place).expect("v1");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "motion_removed init");

        // Resolve initial engine IDs for `anim_box` and `child_txt`.
        let elem_root_id = |built: &Built,
                            comp: ComponentId,
                            view: &nux_machine::ComponentView,
                            remap: &IdRemap,
                            elem_id: &str| {
            let obj = built.names.object(comp, elem_id).expect("object id");
            let (el, _pos) = built.plan.made_object(comp, obj).expect("made object");
            let ids = super::collect_old_element_ids(&built.plan, comp, view, &view.shared_defs, remap);
            ids.get(&el).expect("element ids")[0]
        };
        let anim_id1 = elem_root_id(&v1, card1, &view1, &IdRemap::identity(), "anim_box");
        let child_id1 = elem_root_id(&v1, card1, &view1, &IdRemap::identity(), "child_txt");

        // Advance 600ms into 1000ms linear 1.0 -> 0.0 opacity fade: live opacity ≈ 0.4!
        live_scene.advance(0.6);
        let anim_node1 = live_scene
            .resolve_ref(nux_engine::ObjectRef::Id(anim_id1))
            .expect("anim_box node alive");
        let mid_opacity = live_scene.transforms.render_opacity(anim_node1);
        assert!(
            (mid_opacity - 0.4).abs() < 0.05,
            "expected mid-flight opacity ≈ 0.4 after 600ms, got {mid_opacity}"
        );

        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. }
                | Write::Play { motion: id, .. }
                | Write::PlayFollow { motion: id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card1,
            card2,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pair_same_structure(&v1, &v2),
        )
        .expect("adopt removing motion");

        apply_ops_to_live_scene(&mut live_scene, &adopted.operations, "motion_removed adopt");
        live_scene.advance(0.0);

        let anim_id2 = elem_root_id(&v2, card2, &adopted.view, &adopted.remap, "anim_box");
        let child_id2 = elem_root_id(&v2, card2, &adopted.view, &adopted.remap, "child_txt");

        let anim_node2 = live_scene
            .resolve_ref(nux_engine::ObjectRef::Id(anim_id2))
            .expect("adopted anim_box node alive");
        let restored_opacity = live_scene.transforms.render_opacity(anim_node2);
        assert!(
            (restored_opacity - 1.0).abs() < 1e-4,
            "removing motion must restore anim_box opacity to 1.0, got {restored_opacity}"
        );
        assert_eq!(
            child_id2, child_id1,
            "paired child_txt must be rescued via MoveId when anim_box is recreated"
        );
        assert_eq!(live_scene.collect_subtree_text(0), vec!["Child".to_owned()]);
    }

    #[test]
    fn adopt_component_view_removed_keyed_row_exits_with_original_text_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-5 Finding P2 #3: When a keyed `for` row is removed by the adopted plan while
        // the row template changes (`"Original"` -> `"Replacement"`), the removed row must NOT
        // be reconciled against the new template; it must drop directly with its cached exit
        // animation so it displays `"Original"` while exiting.
        let make_src = |prefix: &str| {
            format!(
                r##"
routes nav
  card "/"

event client opened()

keyframes fade_out
  0% opacity=1
  100% opacity=0

shape RowEntry
  k: string
  label: string

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card(rows=[]) presentation="cover"

component RowBadge
  props
    label: string
  view
    box id="row_box" width=80 height=30 -primer-exit-animation="fade_out 200ms linear"
      text `{prefix}-${{label}}` id="row_lbl"

component Card
  props
    rows: RowEntry[]
  view
    column id="root_col"
      for row in rows key=row.k
        RowBadge(label=row.label)
"##
            )
        };

        let make_row = |k: &str, label: &str| {
            Value::Record(vec![Value::Text(k.to_owned()), Value::Text(label.to_owned())])
        };
        let rows_ab = Value::List(vec![make_row("a", "A"), make_row("b", "B")]);
        let rows_a = Value::List(vec![make_row("a", "A")]);

        let v1 = build_empty(&make_src("Original"), "opened");
        let v2 = build_empty(&make_src("Replacement"), "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card1 = component_by_name(&v1.plan, "Card");
        let card2 = component_by_name(&v2.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card1, &[(0, rows_ab)], &[], env.clone(), place).expect("v1");
        assert!(!view1.exit_defs.is_empty(), "row exit_def must be cached on Card");
        let exit_def_id = view1.exit_defs[0].1;

        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "removed_row_exit init");
        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["Original-A".to_owned(), "Original-B".to_owned()]
        );

        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card1,
            card2,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[(0, rows_a)],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pair_same_structure(&v1, &v2),
        )
        .expect("adopt removing keyed row b with template update");

        let ops = decode_full_nxcb(&adopted.operations);
        assert!(
            ops.iter()
                .any(|op| matches!(op, FullNxcbOp::Drop { exit_def: Some(def), .. } if *def == exit_def_id)),
            "removed keyed row must emit Drop with cached exit_def={exit_def_id}, got: {ops:?}"
        );
        assert_eq!(adopted.nested.len(), 1, "removed row must be omitted from migrated nested");

        apply_ops_to_live_scene(&mut live_scene, &adopted.operations, "removed_row_exit apply");
        // At t=0 while row b is exiting, row a has updated to "Replacement-A" while exiting
        // row b STILL shows "Original-B" (never mutated to "Replacement-B")!
        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["Replacement-A".to_owned(), "Original-B".to_owned()]
        );

        // After advancing past the 200ms exit animation, row b is gone and only row a remains.
        live_scene.advance(0.35);
        assert_eq!(live_scene.collect_subtree_text(0), vec!["Replacement-A".to_owned()]);
    }

    #[test]
    fn adopt_component_view_reuses_shared_transition_defs_across_padding_toggles_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-5 Finding P2 #4: Repeatedly adding and removing padding on a paired box with
        // an unchanged background-color transition recreates the owning box (when padding is
        // removed), but must reuse the existing parentless `shared_defs` engine ID every time
        // with ZERO new parentless `Create` ops and ZERO leaked definitions in `Scene`!
        let make_src = |with_padding: bool| {
            let pad = if with_padding { " padding=12" } else { "" };
            format!(
                r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state active = false
  view
    column id="root_col"
      box id="tbox" width=60 height=30{pad} background-color=(active ? "#224466" : "#112233") transition="background-color 200ms ease"
"##
            )
        };

        let v_no_pad = build_empty(&make_src(false), "opened");
        let v_pad = build_empty(&make_src(true), "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card_no_pad = component_by_name(&v_no_pad.plan, "Card");
        let card_pad = component_by_name(&v_pad.plan, "Card");

        let (mut cur_view, mut cur_nested, init_writes) =
            nux_machine::component_view(&v_no_pad.plan, card_no_pad, &[], &[], env.clone(), place).expect("v0");
        assert!(
            !cur_view.shared_defs.is_empty(),
            "transitioned box must register parentless shared_defs"
        );
        let orig_shared_ids: Vec<u64> = cur_view.shared_defs.iter().map(|&(_, id)| id).collect();

        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "pad_toggle init");
        let base_alive_count = live_scene.alive_node_count();

        let mut cur_remap = IdRemap::identity();
        let mut cur_next = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let pairs_add = pair_same_structure(&v_no_pad, &v_pad);
        let pairs_rm = pair_same_structure(&v_pad, &v_no_pad);

        for cycle in 0..4 {
            // Toggle ON: no_pad -> pad
            let added = adopt_component_view(
                &v_no_pad.plan,
                &v_pad.plan,
                card_no_pad,
                card_pad,
                &cur_view,
                &cur_nested,
                &cur_remap,
                cur_next,
                &[],
                SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
                env.clone(),
                place,
                &pairs_add,
            )
            .expect("toggle pad ON");
            let ops_add = decode_full_nxcb(&added.operations);
            assert!(
                !ops_add.iter().any(|op| matches!(op, FullNxcbOp::Create { parent: None, .. })),
                "cycle {cycle} pad ON must emit ZERO parentless Create ops, got: {ops_add:?}"
            );
            apply_ops_to_live_scene(&mut live_scene, &added.operations, "pad_toggle ON");
            let shared_add: Vec<u64> = added
                .view
                .shared_defs
                .iter()
                .map(|&(_, m)| added.remap.to_engine(m))
                .collect();
            assert_eq!(shared_add, orig_shared_ids, "cycle {cycle} pad ON must reuse exact shared_defs");

            // Toggle OFF: pad -> no_pad (recreates tbox due to removed padding property!)
            let removed = adopt_component_view(
                &v_pad.plan,
                &v_no_pad.plan,
                card_pad,
                card_no_pad,
                &added.view,
                &added.nested,
                &added.remap,
                added.next_engine_id,
                &[],
                SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
                env.clone(),
                place,
                &pairs_rm,
            )
            .expect("toggle pad OFF");
            let ops_rm = decode_full_nxcb(&removed.operations);
            assert!(
                !ops_rm.iter().any(|op| matches!(op, FullNxcbOp::Create { parent: None, .. })),
                "cycle {cycle} pad OFF (box recreate) must emit ZERO parentless Create ops, got: {ops_rm:?}"
            );
            apply_ops_to_live_scene(&mut live_scene, &removed.operations, "pad_toggle OFF");
            let shared_rm: Vec<u64> = removed
                .view
                .shared_defs
                .iter()
                .map(|&(_, m)| removed.remap.to_engine(m))
                .collect();
            assert_eq!(
                shared_rm, orig_shared_ids,
                "cycle {cycle} pad OFF must reuse exact shared_defs IDs {orig_shared_ids:?}"
            );
            assert_eq!(
                live_scene.alive_node_count(),
                base_alive_count,
                "cycle {cycle} alive_node_count must stay bounded with zero leaked nodes"
            );

            cur_view = removed.view;
            cur_nested = removed.nested;
            cur_remap = removed.remap;
            cur_next = removed.next_engine_id;
        }
    }

    #[test]
    fn adopt_component_view_400_flat_siblings_is_linear_and_fast() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-5 Finding P2 #5: Indexing seated children once in `TreeOrderCtx::build` keeps
        // flat multi-hundred-sibling reconciliation linear rather than quadratic.
        let mut src = String::from(
            r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  view
    column id="root_col"
"##,
        );
        for i in 0..400 {
            src.push_str(&format!("      box id=\"b{i}\" width=10 height=10\n"));
        }

        let v = build_empty(&src, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card = component_by_name(&v.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v.plan, card, &[], &[], env.clone(), place).expect("v400");
        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let pairs = pair_same_structure(&v, &v);

        let started = std::time::Instant::now();
        let adopted = adopt_component_view(
            &v.plan,
            &v.plan,
            card,
            card,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs,
        )
        .expect("400-sibling no-op adopt");
        let elapsed = started.elapsed();

        let ops = decode_full_nxcb(&adopted.operations);
        assert!(
            !ops.iter().any(|op| matches!(
                op,
                FullNxcbOp::Create { .. } | FullNxcbOp::Drop { .. } | FullNxcbOp::Move { .. }
            )),
            "400-sibling no-op adopt must emit zero Create/Drop/Move ops"
        );
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "400-sibling no-op adopt took too long ({elapsed:?}), suggesting quadratic traversal"
        );
    }

    #[test]
    fn adopt_component_view_prepended_box_does_not_steal_paired_transition_def_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-6 Finding P1 #1: Prepending a new unpaired box with the same easing before a
        // paired transitioned box must reserve the paired box's shared definition FIRST (Pass 0
        // globally) so the prepended box allocates its own definition rather than stealing the
        // paired box's ID, and a subsequent easing change succeeds cleanly on a live Scene.
        let src_v1 = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state active = false
  view
    column id="root_col"
      box id="kept_box" width=40 height=20 background-color=(active ? "#224466" : "#112233") transition="background-color 200ms ease"
"##;
        let src_v2 = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state active = false
  view
    column id="root_col"
      box id="prepended_box" width=40 height=20 background-color=(active ? "#335577" : "#112233") transition="background-color 200ms ease"
      box id="kept_box" width=40 height=20 background-color=(active ? "#224466" : "#112233") transition="background-color 200ms ease"
"##;
        let src_v3 = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state active = false
  view
    column id="root_col"
      box id="prepended_box" width=40 height=20 background-color=(active ? "#335577" : "#112233") transition="background-color 200ms ease-in-out"
      box id="kept_box" width=40 height=20 background-color=(active ? "#224466" : "#112233") transition="background-color 200ms ease"
"##;

        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");
        let v3 = build_empty(src_v3, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card1 = component_by_name(&v1.plan, "Card");
        let card2 = component_by_name(&v2.plan, "Card");
        let card3 = component_by_name(&v3.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card1, &[], &[], env.clone(), place).expect("v1");
        assert!(!view1.shared_defs.is_empty());
        let orig_kept_shared_id = view1.shared_defs[0].1;

        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "prepend_shared_def init");

        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;

        // v1 -> v2: prepend box with same easing, pairing root_col and kept_box.
        let pairs_12 = vec![
            (key_by_id(&v1, "Card", "root_col"), key_by_id(&v2, "Card", "root_col")),
            (key_by_id(&v1, "Card", "kept_box"), key_by_id(&v2, "Card", "kept_box")),
        ];
        let a12 = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card1,
            card2,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &pairs_12,
        )
        .expect("v1 -> v2 prepend shared def");
        apply_ops_to_live_scene(&mut live_scene, &a12.operations, "prepend_shared_def v1->v2");

        // Both boxes must have distinct live shared_def engine IDs, and kept_box must keep its own!
        let v2_shared_engine: Vec<u64> = a12
            .view
            .shared_defs
            .iter()
            .map(|&(_, m)| a12.remap.to_engine(m))
            .collect();
        assert_eq!(v2_shared_engine.len(), 2, "expected 2 distinct shared_defs, got {v2_shared_engine:?}");
        assert_ne!(v2_shared_engine[0], v2_shared_engine[1], "prepended box must not alias kept_box's def");
        assert!(
            v2_shared_engine.contains(&orig_kept_shared_id),
            "kept_box must retain its original shared_def id {orig_kept_shared_id}, got {v2_shared_engine:?}"
        );

        // v2 -> v3: change easing on prepended_box; must apply cleanly with zero NoSuchObject errors!
        let pairs_23 = pair_same_structure(&v2, &v3);
        let a23 = adopt_component_view(
            &v2.plan,
            &v3.plan,
            card2,
            card3,
            &a12.view,
            &a12.nested,
            &a12.remap,
            a12.next_engine_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs_23,
        )
        .expect("v2 -> v3 easing update");
        apply_ops_to_live_scene(&mut live_scene, &a23.operations, "prepend_shared_def v2->v3");
    }

    #[test]
    fn adopt_component_view_swapped_nested_conditionals_drops_obsolete_column_and_label_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-6 Finding P1 #2: Swapping two visible nested conditionals' nesting order while
        // removing padding from the old inner column and deleting one of its labels must NOT
        // suppress drops early based on an unvisited outer holder; `finalize_drops_with_moves`
        // must remove the obsolete column and deleted label from the live Scene cleanly.
        let src_v1 = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state outer = true
  state inner = true
  view
    column id="root_col"
      if outer
        column id="outer_col"
          if inner
            column id="inner_col" padding=12
              text "Keep" id="keep_lbl"
              text "Delete" id="del_lbl"
"##;
        let src_v2 = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state outer = true
  state inner = true
  view
    column id="root_col"
      if inner
        column id="inner_col"
          text "Keep" id="keep_lbl"
          if outer
            column id="outer_col"
"##;

        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card1 = component_by_name(&v1.plan, "Card");
        let card2 = component_by_name(&v2.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card1, &[], &[], env.clone(), place).expect("v1");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "swap_cond init");
        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["Keep".to_owned(), "Delete".to_owned()]
        );

        let elem_root_id = |built: &Built,
                            comp: ComponentId,
                            view: &nux_machine::ComponentView,
                            remap: &IdRemap,
                            elem_id: &str| {
            let obj = built.names.object(comp, elem_id).expect("object id");
            let (el, _pos) = built.plan.made_object(comp, obj).expect("made object");
            let ids = super::collect_old_element_ids(&built.plan, comp, view, &view.shared_defs, remap);
            ids.get(&el).expect("element ids")[0]
        };
        let old_inner_col_id = elem_root_id(&v1, card1, &view1, &IdRemap::identity(), "inner_col");
        let old_outer_col_id = elem_root_id(&v1, card1, &view1, &IdRemap::identity(), "outer_col");
        let old_keep_lbl_id = elem_root_id(&v1, card1, &view1, &IdRemap::identity(), "keep_lbl");

        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let pairs = vec![
            (key_by_id(&v1, "Card", "root_col"), key_by_id(&v2, "Card", "root_col")),
            (key_by_id(&v1, "Card", "outer_col"), key_by_id(&v2, "Card", "outer_col")),
            (key_by_id(&v1, "Card", "inner_col"), key_by_id(&v2, "Card", "inner_col")),
            (key_by_id(&v1, "Card", "keep_lbl"), key_by_id(&v2, "Card", "keep_lbl")),
        ];
        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card1,
            card2,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pairs,
        )
        .expect("swap nested conditionals adopt");
        apply_ops_to_live_scene(&mut live_scene, &adopted.operations, "swap_cond adopt");

        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["Keep".to_owned()],
            "deleted label must be gone from live Scene"
        );
        assert!(
            live_scene.resolve_ref(nux_engine::ObjectRef::Id(old_inner_col_id)).is_none(),
            "obsolete inner_col (id={old_inner_col_id}) must be dropped from live Scene"
        );
        assert!(
            live_scene.resolve_ref(nux_engine::ObjectRef::Id(old_outer_col_id)).is_some(),
            "retained outer_col must remain live"
        );
        assert!(
            live_scene.resolve_ref(nux_engine::ObjectRef::Id(old_keep_lbl_id)).is_some(),
            "rescued keep_lbl must remain live"
        );
    }

    #[test]
    fn adopt_component_view_slotted_row_descendant_initializes_from_adopted_row_item() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-6 Finding P2 #3: For a keyed `for` row hosting a slotted wrapper
        // (`Row -> Wrapper -> Badge(prefix=row.label)`), changing row item `"Old"` -> `"New"`
        // while adding `state derived = prefix` under `PreserveLive` must initialize `derived`
        // from the adopted `"New"` row item while preserving live `taps`.
        let make_src = |with_derived: bool| {
            let derived_slot = if with_derived { "\n  state derived = prefix" } else { "" };
            format!(
                r##"
routes nav
  card "/"

event client opened()

shape RowEntry
  k: string
  label: string

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card(rows=[]) presentation="cover"

component Wrapper
  slot
  view
    column id="wrap_col"
      children

component Badge
  props
    prefix: string
  state taps = 0{derived_slot}
  view
    text `${{prefix}}` id="badge_txt"

component Card
  props
    rows: RowEntry[]
  view
    column id="root_col"
      for row in rows key=row.k
        Wrapper
          Badge(prefix=row.label)
"##
            )
        };

        let make_row = |k: &str, label: &str| {
            Value::Record(vec![Value::Text(k.to_owned()), Value::Text(label.to_owned())])
        };
        let rows_old = Value::List(vec![make_row("a", "Old")]);
        let rows_new = Value::List(vec![make_row("a", "New")]);

        let v1 = build_empty(&make_src(false), "opened");
        let v2 = build_empty(&make_src(true), "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card1 = component_by_name(&v1.plan, "Card");
        let card2 = component_by_name(&v2.plan, "Card");

        let (view1, mut nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card1, &[(0, rows_old)], &[], env.clone(), place).expect("v1");
        let badge_idx = nested1
            .iter()
            .position(|n| n.state.slots.len() == 1)
            .expect("slotted Badge nested node");
        // Mutate live `taps = 7` on Badge.
        nested1[badge_idx].state.slots[0] = Value::Number(Number::saturate(7.0));

        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "slotted_row init");
        assert_eq!(live_scene.collect_subtree_text(0), vec!["Old".to_owned()]);

        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card1,
            card2,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[(0, rows_new)],
            SlotAdoptionPolicy::PreserveLive,
            env,
            place,
            &pair_same_structure(&v1, &v2),
        )
        .expect("adopt slotted row descendant");
        apply_ops_to_live_scene(&mut live_scene, &adopted.operations, "slotted_row adopt");
        assert_eq!(live_scene.collect_subtree_text(0), vec!["New".to_owned()]);
        assert_eq!(adopted.nested.len(), nested1.len());
        assert_eq!(
            adopted.nested[badge_idx].state.slots,
            vec![Value::Number(Number::saturate(7.0)), Value::Text("New".to_owned())],
            "slotted Badge must preserve live taps=7 AND initialize derived=\"New\" from adopted row"
        );
    }

    #[test]
    fn adopt_component_view_removing_site_override_rewrites_nested_binding_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-6 Finding P2 #5: Removing a use-site override (`Badge width=240` -> `Badge`)
        // when `Badge`'s root box has a dynamic binding `width=w` (`w = 100`) must invalidate
        // `Badge`'s cached `written` binding so reactive follow rewrites `width = 100` to the
        // live Scene instead of leaving it stuck at `240`.
        let make_src = |override_width: bool| {
            let site_attr = if override_width { " width=240" } else { "" };
            format!(
                r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Badge
  state w = 100
  view
    box id="badge_box" width=w height=40

component Card
  view
    column id="root_col"
      Badge{site_attr}
"##
            )
        };

        let v1 = build_empty(&make_src(true), "opened");
        let v2 = build_empty(&make_src(false), "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card1 = component_by_name(&v1.plan, "Card");
        let card2 = component_by_name(&v2.plan, "Card");
        let badge1 = component_by_name(&v1.plan, "Badge");
        let badge2 = component_by_name(&v2.plan, "Badge");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card1, &[], &[], env.clone(), place).expect("v1");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "site_override init");
        live_scene.advance(0.0);

        let badge_box_id = |built: &Built, comp: ComponentId, state: &nux_machine::ComponentView, remap: &IdRemap| {
            let obj = built.names.object(comp, "badge_box").expect("badge_box obj");
            let (el, _pos) = built.plan.made_object(comp, obj).expect("badge_box made");
            let ids = super::collect_old_element_ids(&built.plan, comp, state, &state.shared_defs, remap);
            ids.get(&el).expect("element ids")[0]
        };
        let box_id1 = badge_box_id(&v1, badge1, &nested1[0].state, &IdRemap::identity());
        let node1 = live_scene
            .resolve_ref(nux_engine::ObjectRef::Id(box_id1))
            .expect("badge_box node1");
        let bounds1 = live_scene.node_world_bounds(node1.0).expect("bounds1");
        assert!(
            (bounds1.width() - 240.0).abs() < 0.5,
            "initial Badge with width=240 override must measure 240px, got {:?}",
            bounds1
        );

        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card1,
            card2,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pair_same_structure(&v1, &v2),
        )
        .expect("adopt removing site width override");
        apply_ops_to_live_scene(&mut live_scene, &adopted.operations, "site_override adopt");
        live_scene.advance(0.0);

        let box_id2 = badge_box_id(&v2, badge2, &adopted.nested[0].state, &adopted.remap);
        let node2 = live_scene
            .resolve_ref(nux_engine::ObjectRef::Id(box_id2))
            .expect("badge_box node2");
        let bounds2 = live_scene.node_world_bounds(node2.0).expect("bounds2");
        assert!(
            (bounds2.width() - 100.0).abs() < 0.5,
            "removing site override must rewrite Badge's binding width=100 to live Scene, got {:?}",
            bounds2
        );
    }

    #[test]
    fn adopt_component_view_easing_change_with_prepended_old_easing_box_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-7 Finding P1 #1: When an edit BOTH changes a paired box's easing (`ease` ->
        // `ease-in-out`) AND prepends an unpaired box using the old easing (`ease`), Pass 1/2
        // must NOT steal the paired box's retained interpolator ID, and a subsequent easing
        // change must apply cleanly to a live Scene with zero `NoSuchObject` errors.
        let src_v1 = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state active = false
  view
    column id="root_col"
      box id="kept_box" width=40 height=20 background-color=(active ? "#224466" : "#112233") transition="background-color 200ms ease"
"##;
        let src_v2 = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state active = false
  view
    column id="root_col"
      box id="prepended_box" width=40 height=20 background-color=(active ? "#335577" : "#112233") transition="background-color 200ms ease"
      box id="kept_box" width=40 height=20 background-color=(active ? "#224466" : "#112233") transition="background-color 200ms ease-in-out"
"##;
        let src_v3 = r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state active = false
  view
    column id="root_col"
      box id="prepended_box" width=40 height=20 background-color=(active ? "#335577" : "#112233") transition="background-color 200ms ease"
      box id="kept_box" width=40 height=20 background-color=(active ? "#224466" : "#112233") transition="background-color 200ms ease-out"
"##;

        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");
        let v3 = build_empty(src_v3, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card1 = component_by_name(&v1.plan, "Card");
        let card2 = component_by_name(&v2.plan, "Card");
        let card3 = component_by_name(&v3.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card1, &[], &[], env.clone(), place).expect("v1");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "easing_prepend init");

        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;

        let pairs_12 = vec![
            (key_by_id(&v1, "Card", "root_col"), key_by_id(&v2, "Card", "root_col")),
            (key_by_id(&v1, "Card", "kept_box"), key_by_id(&v2, "Card", "kept_box")),
        ];
        let a12 = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card1,
            card2,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env.clone(),
            place,
            &pairs_12,
        )
        .expect("v1 -> v2 change easing while prepending box with old easing");
        apply_ops_to_live_scene(&mut live_scene, &a12.operations, "easing_prepend v1->v2");

        let v2_shared_engine: Vec<u64> = a12
            .view
            .shared_defs
            .iter()
            .map(|&(_, m)| a12.remap.to_engine(m))
            .collect();
        assert_eq!(v2_shared_engine.len(), 2, "expected 2 distinct shared_defs, got {v2_shared_engine:?}");
        assert_ne!(
            v2_shared_engine[0], v2_shared_engine[1],
            "prepended box must not alias kept_box's retained interpolator ID"
        );

        let a23 = adopt_component_view(
            &v2.plan,
            &v3.plan,
            card2,
            card3,
            &a12.view,
            &a12.nested,
            &a12.remap,
            a12.next_engine_id,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pair_same_structure(&v2, &v3),
        )
        .expect("v2 -> v3 second easing change");
        apply_ops_to_live_scene(&mut live_scene, &a23.operations, "easing_prepend v2->v3");
    }

    #[test]
    fn adopt_session_covered_page_recreated_root_stays_asleep_beneath_overlay_in_live_scene() {
        // Round-7 Finding P1 #2: When a covered page (`asleep == true`) beneath a
        // `presentation="none"` overlay has its root recreated in Step 3 (e.g. removing an
        // animation on the root), Step 4 must sleep the newly created root so it stays hidden
        // beneath the overlay until the overlay pops!
        let make_src = |with_anim: bool| {
            let anim = if with_anim { " animation=\"fade_out 1000ms linear\"" } else { "" };
            format!(
                r##"
routes nav
  home "/"
  detail "/detail"

event client opened()

keyframes fade_out
  0% opacity=1
  100% opacity=0

component App
  on opened
    open_home
  action open_home
    nav = push(nav, path("home"))
  action open_detail
    nav = push(nav, path("detail"))
  action close_detail
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=open_detail) presentation="cover"
      if e.name == "detail"
        Detail(close=close_detail) presentation="none"

component Home
  props
    go: action
  view
    column id="home_col"{anim}
      button id="go_btn" press=go
        text "Go" id="go_txt"
      text "HomeHidden" id="home_hidden"

component Detail
  props
    close: action
  view
    column id="detail_col"
      button id="close_btn" press=close
        text "DetailTop" id="detail_top"
"##
            )
        };

        let v1 = build_empty(&make_src(true), "opened");
        let v2 = build_empty(&make_src(false), "opened");

        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open v1");
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let home_page = session.presented(0).expect("home page").presentation;

        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        let init_ops = drain_round(&mut session, home_page);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "covered_sleep init");
        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["Go".to_owned(), "HomeHidden".to_owned()]
        );

        // Push `presentation="none"` Detail overlay covering Home (Home goes asleep).
        let go_btn_id = live_id_by_authored(&session, &v1.names, home_page, "Home", "go_btn");
        session
            .delivery()
            .unwrap()
            .scene_press(home_page, PressTarget::Created(go_btn_id), &[], 300)
            .unwrap();
        let detail_pres = session.presented(1).expect("detail overlay").presentation;
        session.write_phase(detail_pres, Phase::Entering).expect("entering");
        let overlay_ops = drain_round(&mut session, home_page);
        apply_ops_to_live_scene(&mut live_scene, &overlay_ops, "covered_sleep detail");
        session.write_phase(detail_pres, Phase::Idle).expect("idle");
        assert_eq!(live_scene.collect_subtree_text(0), vec!["DetailTop".to_owned()]);
        assert!(
            session
                .device()
                .alive
                .view
                .of(Instance(home_page.instance))
                .expect("home iv")
                .asleep,
            "Home must be asleep beneath Detail before adopt"
        );

        // Adopt v2 removing `animation` from Home's root `home_col` (recreating Home's root).
        let pairs = pair_same_structure(&v1, &v2);
        session.adopt(v2.plan, &pairs).expect("adopt removing covered root anim");
        let adopt_ops = drain_round(&mut session, home_page);
        apply_ops_to_live_scene(&mut live_scene, &adopt_ops, "covered_sleep adopt");

        // Home's recreated root MUST remain asleep beneath Detail (NOT leaking HomeHidden)!
        assert!(
            session
                .device()
                .alive
                .view
                .of(Instance(home_page.instance))
                .expect("home iv after adopt")
                .asleep,
            "Home must remain asleep after recreating its root beneath Detail"
        );
        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["DetailTop".to_owned()],
            "Home's recreated root must stay asleep and hidden beneath Detail"
        );

        // Pop Detail overlay -> Home wakes cleanly and renders `"Go"` and `"HomeHidden"`.
        let close_btn_id = live_id_by_authored(&session, &v2.names, detail_pres, "Detail", "close_btn");
        session
            .delivery()
            .unwrap()
            .scene_press(home_page, PressTarget::Created(close_btn_id), &[], 400)
            .unwrap();
        session.write_phase(detail_pres, Phase::Exiting).expect("detail exiting");
        session.left(detail_pres).expect("detail left");
        let pop_ops = drain_round(&mut session, home_page);
        apply_ops_to_live_scene(&mut live_scene, &pop_ops, "covered_sleep pop detail");
        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["Go".to_owned(), "HomeHidden".to_owned()]
        );
    }

    #[test]
    fn adopt_component_view_adding_site_override_writes_constant_over_nested_binding_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-7 Finding P2 #3: Adding a constant use-site override (`Badge` -> `Badge width=240`)
        // over a retained child binding (`state w = 100`, `box width=w`) must emit `width = 240`
        // in Step 3 instead of skipping because the child has a binding (which Step 4 suppresses).
        let make_src = |override_width: bool| {
            let site_attr = if override_width { " width=240" } else { "" };
            format!(
                r##"
routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Badge
  state w = 100
  view
    box id="badge_box" width=w height=40

component Card
  view
    column id="root_col"
      Badge{site_attr}
"##
            )
        };

        let v1 = build_empty(&make_src(false), "opened");
        let v2 = build_empty(&make_src(true), "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card1 = component_by_name(&v1.plan, "Card");
        let card2 = component_by_name(&v2.plan, "Card");
        let badge1 = component_by_name(&v1.plan, "Badge");
        let badge2 = component_by_name(&v2.plan, "Badge");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card1, &[], &[], env.clone(), place).expect("v1");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "add_site_override init");
        live_scene.advance(0.0);

        let badge_box_id = |built: &Built, comp: ComponentId, state: &nux_machine::ComponentView, remap: &IdRemap| {
            let obj = built.names.object(comp, "badge_box").expect("badge_box obj");
            let (el, _pos) = built.plan.made_object(comp, obj).expect("badge_box made");
            let ids = super::collect_old_element_ids(&built.plan, comp, state, &state.shared_defs, remap);
            ids.get(&el).expect("element ids")[0]
        };
        let box_id1 = badge_box_id(&v1, badge1, &nested1[0].state, &IdRemap::identity());
        let node1 = live_scene
            .resolve_ref(nux_engine::ObjectRef::Id(box_id1))
            .expect("badge_box node1");
        let bounds1 = live_scene.node_world_bounds(node1.0).expect("bounds1");
        assert!(
            (bounds1.width() - 100.0).abs() < 0.5,
            "initial Badge without override must measure 100px, got {:?}",
            bounds1
        );

        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card1,
            card2,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pair_same_structure(&v1, &v2),
        )
        .expect("adopt adding constant site width=240 override");
        apply_ops_to_live_scene(&mut live_scene, &adopted.operations, "add_site_override adopt");
        live_scene.advance(0.0);

        let box_id2 = badge_box_id(&v2, badge2, &adopted.nested[0].state, &adopted.remap);
        let node2 = live_scene
            .resolve_ref(nux_engine::ObjectRef::Id(box_id2))
            .expect("badge_box node2");
        let bounds2 = live_scene.node_world_bounds(node2.0).expect("bounds2");
        assert!(
            (bounds2.width() - 240.0).abs() < 0.5,
            "adding site width=240 override over child binding must update live Scene to 240px, got {:?}",
            bounds2
        );
    }

    #[test]
    fn adopt_component_view_hiding_guarded_children_exits_with_old_text_in_live_scene() {
        use crate::{IdRemap, SlotAdoptionPolicy, adopt_component_view};

        // Round-7 Finding P2 #4: Hiding a guarded `if shown` around `children` (`RegionKind::Children`
        // with `subject.is_some()`) holding a slotted card with a 200ms exit animation while changing
        // its label `"Old"` -> `"New"` must drop the slotted card with its cached exit animation and
        // preserve `"Old"` while exiting (without updating its text to `"New"` first).
        let make_src = |shown: bool, label: &str| {
            format!(
                r##"
routes nav
  card "/"

event client opened()

keyframes fade_out
  0% opacity=1
  100% opacity=0

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component GuardedWrapper
  slot
  state shown = {shown}
  view
    column id="wrap_col"
      if shown
        children

component ExitingCard
  view
    box id="card_box" width=80 height=30 -primer-exit-animation="fade_out 200ms linear"
      text "{label}" id="card_lbl"

component Card
  view
    column id="root_col"
      GuardedWrapper
        ExitingCard
"##
            )
        };

        let v1 = build_empty(&make_src(true, "Old"), "opened");
        let v2 = build_empty(&make_src(false, "New"), "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card1 = component_by_name(&v1.plan, "Card");
        let card2 = component_by_name(&v2.plan, "Card");

        let (view1, nested1, init_writes) =
            nux_machine::component_view(&v1.plan, card1, &[], &[], env.clone(), place).expect("v1");
        assert!(!view1.exit_defs.is_empty(), "slotted ExitingCard exit_def must be cached");
        let exit_def_id = view1.exit_defs[0].1;

        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "guarded_children init");
        assert_eq!(live_scene.collect_subtree_text(0), vec!["Old".to_owned()]);

        let next1 = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        let adopted = adopt_component_view(
            &v1.plan,
            &v2.plan,
            card1,
            card2,
            &view1,
            &nested1,
            &IdRemap::identity(),
            next1,
            &[],
            SlotAdoptionPolicy::ReevaluateAtRest { overridden_own: &[] },
            env,
            place,
            &pair_same_structure(&v1, &v2),
        )
        .expect("adopt hiding guarded children");

        let ops = decode_full_nxcb(&adopted.operations);
        assert!(
            ops.iter()
                .any(|op| matches!(op, FullNxcbOp::Drop { exit_def: Some(def), .. } if *def == exit_def_id)),
            "hiding guarded children must emit Drop with cached exit_def={exit_def_id}, got: {ops:?}"
        );
        apply_ops_to_live_scene(&mut live_scene, &adopted.operations, "guarded_children hide");
        // At t=0 while exiting, slotted card MUST keep `"Old"` (NOT updated to `"New"`)!
        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["Old".to_owned()],
            "exiting slotted card must keep Old label while playing exit animation"
        );
        // After advancing past 200ms, the exiting card finishes and is removed cleanly.
        live_scene.advance(0.35);
        assert!(
            live_scene.collect_subtree_text(0).is_empty(),
            "exiting slotted card must be removed after 350ms"
        );
    }

    #[test]
    fn adopt_refreshes_cached_event_starts_and_preserves_them_on_refusal() {
        use primer_plan::{Builder, EntrySurface, On, Place, Provides, Start};

        // Plan v1: single server event at EntryId(0).
        let mut b1 = Builder::new("app", "adopt-starts", 1);
        let act1 = b1.action("noop", &[], &[], |_| {});
        let e1 = b1.entry(act1, &[]);
        b1.entry_on_event(e1, Place::Server, "server_only");
        let plan1 = Plan::load(b1.finish(), &Provides::nothing()).expect("plan1 loads");
        let bytes1 = encode_plan(plan1.tables()).expect("plan1 encodes");

        let (mut session, _) = Session::open(&bytes1).expect("open v1");
        assert_eq!(session.start_count(), 1);
        assert_eq!(session.start_event(0), Some(Start { place: Place::Server, event: "server_only" }));
        assert_eq!(session.start_entry_requires_server_answers(0), Some(true));
        assert_eq!(session.start_entry_surface(0), Some(EntrySurface::Server));

        // Plan v2: On::Api at EntryId(0) followed by a client event at EntryId(1)
        // and a server event at EntryId(2), shifting event ordinals.
        let mut b2 = Builder::new("app", "adopt-starts", 2);
        let act2 = b2.action("noop", &[], &[], |_| {});
        let e_api = b2.entry(act2, &[]);
        b2.entry_on(e_api, Place::Client, On::Api);
        let e_client = b2.entry(act2, &[]);
        b2.entry_on_event(e_client, Place::Client, "client_open");
        let e_server = b2.entry(act2, &[]);
        b2.entry_on_event(e_server, Place::Server, "server_push");
        let plan2 = Plan::load(b2.finish(), &Provides::nothing()).expect("plan2 loads");

        // No active record path.
        session.adopt(plan2.clone(), &[]).expect("adopt v2 without active record");
        assert_eq!(session.start_count(), 2);
        assert_eq!(session.start_event(0), Some(Start { place: Place::Client, event: "client_open" }));
        assert_eq!(session.start_event(1), Some(Start { place: Place::Server, event: "server_push" }));
        assert_eq!(session.start_event(2), None);
        assert_eq!(session.start_entry_requires_server_answers(0), Some(false));
        assert_eq!(session.start_entry_requires_server_answers(1), Some(true));
        assert_eq!(session.start_entry_surface(0), Some(EntrySurface::Client));
        assert_eq!(session.start_entry_surface(1), Some(EntrySurface::Server));

        // Live record path: adopt a plan whose event entries change order/count while
        // a record is open, and also verify a refused adopt leaves the cache intact.
        let src_v1 = r#"
routes nav
  home "/"

event client first()

component Root
  on first
    go
  action go
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text "v1" id="lbl"
"#;
        let src_v2 = r#"
routes nav
  home "/"

event client zero()
event client first()
event client third()

component Root
  on zero
    go
  on first
    go
  on third
    go
  action go
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text "v2" id="lbl"
"#;
        let live_v1 = build_empty(src_v1, "first");
        let live_v2 = build_empty(src_v2, "zero");
        let (mut live_session, _) = Session::open(&live_v1.plan_bytes).expect("open live v1");
        live_session.delivery().unwrap().start("first", 100).expect("start live v1");
        assert_eq!(live_session.start_count(), 1);
        assert_eq!(live_session.start_event(0), Some(Start { place: Place::Client, event: "first" }));

        // Refused adopt (mismatched root slot type) must preserve v1's cached event starts.
        let bad_src = r#"
routes nav
  home "/"

event client first()
event client other()

component Root
  state count = "wrong-type"
  on first
    go
  on other
    go
  action go
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text "bad" id="lbl"
"#;
        // Start with a numeric slot so adopting a string slot of the same name refuses.
        let typed_v1 = build_empty(
            r#"
routes nav
  home "/"

event client first()

component Root
  state count = 1
  on first
    go
  action go
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text "v1" id="lbl"
"#,
            "first",
        );
        let typed_bad = build_empty(bad_src, "first");
        let (mut refused_session, _) = Session::open(&typed_v1.plan_bytes).expect("open typed v1");
        refused_session.delivery().unwrap().start("first", 100).expect("start typed v1");
        assert!(refused_session.adopt(typed_bad.plan, &[]).is_err(), "incompatible root slot type must refuse");
        assert_eq!(refused_session.start_count(), 1);
        assert_eq!(refused_session.start_event(0), Some(Start { place: Place::Client, event: "first" }));

        // Successful live adopt refreshes event starts to v2's shifted three events.
        let pairs = pair_same_structure(&live_v1, &live_v2);
        live_session.adopt(live_v2.plan, &pairs).expect("adopt live v2");
        assert_eq!(live_session.start_count(), 3);
        assert_eq!(live_session.start_event(0), Some(Start { place: Place::Client, event: "zero" }));
        assert_eq!(live_session.start_event(1), Some(Start { place: Place::Client, event: "first" }));
        assert_eq!(live_session.start_event(2), Some(Start { place: Place::Client, event: "third" }));
        assert_eq!(live_session.start_event(3), None);
    }

    #[test]
    fn encoded_keys_preserve_order_and_round_trip() {
        use nux_machine::{Key, Step};
        use primer_plan::{RegionId, compact_map::EncodedKey};

        use super::{AbOwnerKey, ParentKey, step_path_key};

        let element_keys = [
            ElementKey { component: ComponentId(0), element: 0 },
            ElementKey { component: ComponentId(0), element: 1 },
            ElementKey { component: ComponentId(0), element: u32::MAX },
            ElementKey { component: ComponentId(1), element: 0 },
            ElementKey { component: ComponentId(u32::MAX), element: u32::MAX },
        ];
        for &a in &element_keys {
            assert_eq!(ElementKey::from_raw(a.to_raw()), a);
            for &b in &element_keys {
                assert_eq!(a.cmp(&b), a.to_raw().cmp(&b.to_raw()));
            }
        }

        let parent_keys = [
            ParentKey::File(0),
            ParentKey::File(1),
            ParentKey::File(u32::MAX),
            ParentKey::Id(0),
            ParentKey::Id(1),
            ParentKey::Id(u64::MAX),
        ];
        for &a in &parent_keys {
            assert_eq!(ParentKey::from_raw(a.to_raw()), a);
            for &b in &parent_keys {
                assert_eq!(a.cmp(&b), a.to_raw().cmp(&b.to_raw()));
            }
        }

        let ab_keys = [
            AbOwnerKey::Page(0),
            AbOwnerKey::Page(1),
            AbOwnerKey::Page(2),
            AbOwnerKey::Page(u64::MAX - 1),
            AbOwnerKey::Page(u64::MAX),
            AbOwnerKey::Node(0, None),
            AbOwnerKey::Node(0, Some(0)),
            AbOwnerKey::Node(0, Some(1)),
            AbOwnerKey::Node(0, Some(u32::MAX)),
            AbOwnerKey::Node(1, None),
            AbOwnerKey::Node(1, Some(0)),
            AbOwnerKey::Node(u64::MAX - 1, Some(u32::MAX)),
            AbOwnerKey::Node(u64::MAX, None),
            AbOwnerKey::Node(u64::MAX, Some(0)),
            AbOwnerKey::Node(u64::MAX, Some(u32::MAX)),
        ];
        for &a in &ab_keys {
            assert_eq!(AbOwnerKey::from_raw(a.to_raw()), a);
            for &b in &ab_keys {
                assert_eq!(a.cmp(&b), a.to_raw().cmp(&b.to_raw()));
            }
        }

        // Verify step_path_key injectivity across edge cases with separators in row keys.
        let s1 = vec![Step { region: RegionId(1), key: Key::Row(Value::Text("a:1;2:b".to_owned())) }];
        let s2 = vec![
            Step { region: RegionId(1), key: Key::Row(Value::Text("a".to_owned())) },
            Step { region: RegionId(2), key: Key::Row(Value::Text("b".to_owned())) },
        ];
        assert_ne!(step_path_key(&s1), step_path_key(&s2));
        assert_eq!(step_path_key(&[]), "");
    }

    #[test]
    fn universal_primer_features_mount_wrap_and_scroll_in_live_native_scene() {
        let src = r##"
keyframes widen_gap
  0% gap=4
  100% gap=20

routes nav
  card "/"

event client opened()

component App
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card presentation="cover"

component Card
  state allow_scroll = false
  view
    column width=200 height=600
      box id="pop" popover="auto" width=100 height=40 box-shadow="inset 0 2 6 #00000040"
        text "Popover"
      button commandfor="dlg" command="show-modal" width=100 height=30
        text "Open"
      box id="dlg" width=100 height=40
        text "Dialog"
      row id="wrap_row" width=100 height=80 flex-wrap="wrap" align-content="flex-start"
        box id="w1" width=60 height=30
        box id="w2" width=60 height=30
      column id="scroll_box" width=120 height=80 gap=8 overflow-y="scroll"
        box id="s1" width=100 height=60 flex-shrink=0
        box id="s2" width=100 height=60 flex-shrink=0
        box id="s3" width=100 height=60 flex-shrink=0
      column id="hidden_x_auto_y" width=120 height=80 overflow-x="hidden"
        box id="hx1" width=100 height=60 flex-shrink=0
        box id="hx2" width=100 height=60 flex-shrink=0
      column id="dyn_scroll" width=120 height=80 overflow-x="hidden" overflow-y=(allow_scroll ? "scroll" : "hidden")
        box id="ds1" width=100 height=60 flex-shrink=0
        box id="ds2" width=100 height=60 flex-shrink=0
      column id="anim_scroll" width=120 height=80 overflow-y="auto" animation="widen_gap 300ms linear"
        box id="as1" width=100 height=20 flex-shrink=0
        box id="as2" width=100 height=20 flex-shrink=0
"##;
        let built = build_empty(src, "opened");
        let env = nux_machine::Environment::default();
        let place = nux_machine::Place::default();
        let card = component_by_name(&built.plan, "Card");
        let (_view, _nested, init_writes) =
            nux_machine::component_view(&built.plan, card, &[], &[], env, place).expect("Card view");
        let init_ops = nux_scene_driver::surface_operations(&init_writes).expect("Card init ops");
        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "universal_primer_features");

        // Locate named boxes (`w1`, `w2`, `scroll_box`, `s1`) in the live scene tree.
        let created_ids: Vec<u64> = init_writes
            .iter()
            .filter_map(|w| match w {
                Write::Create { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        let find_named_box = |scene: &nux_engine::Scene, target: &str| -> nux_engine::ObjectRef {
            for &cid in &created_ids {
                let obj_ref = nux_engine::ObjectRef::Id(cid);
                if let Some(node) = scene.resolve_ref(obj_ref)
                    && scene.tree.kind(node) == nux_engine::tree::NodeKind::Box
                    && scene.node_name(node) == Some(target)
                {
                    return obj_ref;
                }
            }
            panic!("missing named box `{target}` in live scene");
        };

        let w1 = live_scene.layout_rect(find_named_box(&live_scene, "w1")).expect("w1 rect");
        let w2 = live_scene.layout_rect(find_named_box(&live_scene, "w2")).expect("w2 rect");
        assert!(
            w2.y >= w1.y + 29.0,
            "flex-wrap=\"wrap\" must wrap w2 onto a second row in native layout: w1={w1:?}, w2={w2:?}"
        );

        let sb_ref = find_named_box(&live_scene, "scroll_box");
        let sb_rect = live_scene.layout_rect(sb_ref).expect("scroll_box rect");
        let s1_ref = find_named_box(&live_scene, "s1");
        let s1_node = live_scene.resolve_ref(s1_ref).expect("s1 node");
        let s1_world_y_before = live_scene.transforms.world(s1_node)[5];
        let scrolled = live_scene.scroll_wheel(
            sb_rect.x + sb_rect.width * 0.5,
            sb_rect.y + sb_rect.height * 0.5,
            0.0,
            40.0,
        );
        assert!(
            scrolled,
            "column with overflow-y=\"scroll\" must scroll under native wheel input (rect={sb_rect:?})"
        );
        live_scene.advance(0.016);
        let s1_world_y_after = live_scene.transforms.world(s1_node)[5];
        assert!(
            (s1_world_y_before - s1_world_y_after - 40.0).abs() < 1.0,
            "expected scroll_wheel(+40) to shift s1 up by 40px: before={s1_world_y_before}, after={s1_world_y_after}"
        );

        // `overflow-x="hidden"` computes Y to `auto` per CSS Overflow 3 -> wheel scrolls Y.
        let hx_rect = live_scene
            .layout_rect(find_named_box(&live_scene, "hidden_x_auto_y"))
            .expect("hidden_x_auto_y rect");
        assert!(
            live_scene.scroll_wheel(
                hx_rect.x + hx_rect.width * 0.5,
                hx_rect.y + hx_rect.height * 0.5,
                0.0,
                30.0,
            ),
            "column with overflow-x=\"hidden\" must compute Y to auto and scroll under wheel input (rect={hx_rect:?})"
        );

        // `overflow-y=(allow_scroll ? "scroll" : "hidden")` starts `hidden` -> wheel must NOT scroll.
        let dyn_rect = live_scene
            .layout_rect(find_named_box(&live_scene, "dyn_scroll"))
            .expect("dyn_scroll rect");
        assert!(
            !live_scene.scroll_wheel(
                dyn_rect.x + dyn_rect.width * 0.5,
                dyn_rect.y + dyn_rect.height * 0.5,
                0.0,
                30.0,
            ),
            "column whose reactive overflow-y currently evaluates to hidden must not scroll under wheel input (rect={dyn_rect:?})"
        );

        // Animated `gap` on an `overflow-y="auto"` column must move `as2` further from `as1` as time advances.
        let as1_ref = find_named_box(&live_scene, "as1");
        let as2_ref = find_named_box(&live_scene, "as2");
        let gap_before = live_scene.layout_rect(as2_ref).expect("as2").y
            - (live_scene.layout_rect(as1_ref).expect("as1").y + 20.0);
        live_scene.advance(0.15);
        let gap_mid = live_scene.layout_rect(as2_ref).expect("as2 mid").y
            - (live_scene.layout_rect(as1_ref).expect("as1 mid").y + 20.0);
        assert!(
            (gap_mid - gap_before - 8.0).abs() < 0.5,
            "gap animation on overflow-y=\"auto\" column must animate content_layout spacing linearly (+8px over 150ms of 4px->20px/300ms): before={gap_before}, mid={gap_mid}"
        );
    }

    #[test]
    fn migrate_record_remaps_swapped_owed_task_ids_and_rejects_incompatible_within() {
        use super::{NewIndex, migrate_record};
        use nux_machine::{Event, EventKind, Moment, OwedTask, Record, RecordId, Side, View, step};
        use primer_plan::{Builder, Plan, Presentation, Provides, TaskId, TaskSchedule};

        let make_plan = |swap: bool, drop_alpha_within: bool| {
            let mut b = Builder::new("app", "adopt-owed-tasks", if swap { 2 } else { 1 });
            b.needs_server(true);
            let comp = b.component("C");
            let r_a = b.route("a", comp, Presentation::Push);
            let r_b = b.route("b", comp, Presentation::Push);
            let noop = b.action("noop", &[], &[], |_| {});
            let show_a = b.action("show_a", &[], &[], |e| { e.go(r_a, false); });
            let show_b = b.action("show_b", &[], &[], |e| { e.go(r_b, false); });
            b.entry(noop, &[]);
            if !swap {
                let ta = b.task("alpha", |e| { e.boolean(true); }, TaskSchedule::After(1_000), show_a);
                if !drop_alpha_within {
                    b.task_within(ta, 5_000);
                }
                let tb = b.task("beta", |e| { e.boolean(false); }, TaskSchedule::After(2_000), show_b);
                b.task_within(tb, 5_000);
            } else {
                let tb = b.task("beta", |e| { e.boolean(false); }, TaskSchedule::After(2_000), show_b);
                b.task_within(tb, 5_000);
                let ta = b.task("alpha", |e| { e.boolean(true); }, TaskSchedule::After(1_000), show_a);
                if !drop_alpha_within {
                    b.task_within(ta, 5_000);
                }
            }
            Plan::load(b.finish(), &Provides::nothing()).unwrap()
        };

        let old_plan = make_plan(false, false);
        let rec0 = Record::new(&old_plan, RecordId(1)).unwrap();
        let s0 = step(
            &old_plan,
            rec0,
            View::default(),
            Event {
                plan: old_plan.name(),
                generation: 0,
                now: Moment(0),
                side: Side::Server,
                kind: EventKind::Start { entry: primer_plan::EntryId(0), fields: vec![] },
            },
        );
        let s1 = step(
            &old_plan,
            s0.record,
            View::default(),
            Event {
                plan: old_plan.name(),
                generation: 0,
                now: Moment(1_000),
                side: Side::Server,
                kind: EventKind::Wake,
            },
        );
        assert_eq!(
            s1.record.owed().tasks,
            vec![OwedTask {
                task: TaskId(0),
                from: Moment(1_000),
                armed: Moment(0),
                due: Moment(0),
            }]
        );

        // Swapped order: `alpha` moves from TaskId(0) to TaskId(1); adoption must remap it.
        let swapped_plan = make_plan(true, false);
        let swapped_idx = NewIndex::build(swapped_plan.tables());
        let migrated = migrate_record(&old_plan, &s1.record, &swapped_plan, &swapped_idx)
            .expect("swapped owed task must migrate cleanly");
        assert_eq!(
            migrated.owed().tasks,
            vec![OwedTask {
                task: TaskId(1),
                from: Moment(1_000),
                armed: Moment(0),
                due: Moment(0),
            }]
        );

        // Removing `within` on `alpha` must be rejected rather than silently misrouting or dropping.
        let incompatible_plan = make_plan(true, true);
        let incompatible_idx = NewIndex::build(incompatible_plan.tables());
        assert!(
            migrate_record(&old_plan, &s1.record, &incompatible_plan, &incompatible_idx).is_err(),
            "dropping within on an owed task must refuse adoption"
        );
    }

    #[test]
    fn adopt_recomputes_e_presented_derives_before_initializing_new_component_slots() {
        let v1_src = r##"
routes nav
  card "/"

event client opened()

component App
  derive ready = top(nav)?.presented ?? false
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card(ready=ready) presentation="cover"

component Card
  props
    ready: boolean
  view
    column id="card_col"
      text (ready ? "ready" : "rising") id="status_txt"
"##;
        let v2_src = r##"
routes nav
  card "/"

event client opened()

component App
  derive ready = top(nav)?.presented ?? false
  on opened
    open_card
  action open_card
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card(ready=ready) presentation="cover"

component Card
  props
    ready: boolean
  state latched = ready
  view
    column id="card_col"
      text (latched ? "latched_true" : "latched_false") id="status_txt"
"##;

        let v1 = build_empty(v1_src, "opened");
        let v2 = build_empty(v2_src, "opened");

        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open v1");
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let card_page = session.presented(0).expect("card page").presentation;

        let mut live_scene = nux_engine::Scene::with_size(400.0, 800.0);
        let init_ops = drain_round(&mut session, card_page);
        apply_ops_to_live_scene(&mut live_scene, &init_ops, "epresented_adopt init");
        assert_eq!(live_scene.collect_subtree_text(0), vec!["rising".to_owned()]);

        // Settle the route so `e.presented` and root `derive ready` are `true`.
        session.delivery().unwrap().presentation_settled(card_page, 300).unwrap();
        let settle_ops = drain_round(&mut session, card_page);
        apply_ops_to_live_scene(&mut live_scene, &settle_ops, "epresented_adopt settle");
        assert_eq!(live_scene.collect_subtree_text(0), vec!["ready".to_owned()]);

        // Adopt v2 which adds `state latched = ready`: `ready` MUST already be recomputed
        // with the preserved settlement mark before `latched` initializes!
        let pairs = pair_same_structure(&v1, &v2);
        session.adopt(v2.plan.clone(), &pairs).expect("adopt v2");
        let adopt_ops = drain_round(&mut session, card_page);
        apply_ops_to_live_scene(&mut live_scene, &adopt_ops, "epresented_adopt v2");
        assert_eq!(
            live_scene.collect_subtree_text(0),
            vec!["latched_true".to_owned()],
            "newly added own slot initialized from a root derive reading e.presented must see true after adopt"
        );
    }
}
