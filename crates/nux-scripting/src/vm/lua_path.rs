// Translated from:
// /Users/levi/dev/oss/rive-runtime/src/lua/renderer/lua_path.cpp
// Installed directly on `nux_luau_vm`'s tagged plain userdata + direct-field
// `GETTABLEKS` getters + `HostCtx` functions (modeled on `lua_mat2d.rs`).
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use crate::luau::vm::{self, HostCtx, HostError};
#[cfg(test)]
use crate::luau::{AnyUserData, Value};
use crate::luau::{Error, Lua, Result, Table};
use nux_render_api::{Factory as RenderFactory, FillRule, RawPath as RenderRawPath, RenderPath};
use crate::ScriptNode;
use nux_kernels::{
    math::{
        contour_measure::{ContourMeasure, ContourMeasureIter, RefCntContourMeasureIter},
        mat2d::Mat2D,
        path_measure::PathMeasure,
        path_types::{PathVerb, path_verb_to_point_count},
        raw_path::RawPath,
        vec2d::Vec2D,
    },
    renderer::{from_render_raw_path, to_render_raw_path},
};

use super::host_memory_budget::{HostMemoryBudget, HostMemoryCharge, grown_capacity};
use super::lua_artboards::ScriptedNode as LuaScriptedNode;
use super::lua_mat2d::{MAT2D_USERDATA_TAG, ScriptedMat2D};
use super::userdata_tags::{
    HostFn, borrow_tagged, borrow_tagged_mut, check_tagged_userdata, dispatch_namecall,
    install_methods_and_meta_tag, push_cached_method,
};

const PATH_USERDATA_TAG: u8 = super::userdata_tags::PATH;
const PATH_COMMAND_USERDATA_TAG: u8 = super::userdata_tags::PATH_COMMAND;
const CONTOUR_MEASURE_USERDATA_TAG: u8 = super::userdata_tags::CONTOUR_MEASURE;
const PATH_MEASURE_USERDATA_TAG: u8 = super::userdata_tags::PATH_MEASURE;

const PATH_METHODS_KEY: &str = "nuxie.path.methods";
const CONTOUR_MEASURE_METHODS_KEY: &str = "nuxie.contour_measure.methods";
const PATH_MEASURE_METHODS_KEY: &str = "nuxie.path_measure.methods";

const PATH_METHODS: &[(&str, HostFn)] = &[
    ("moveTo", path_move_to),
    ("lineTo", path_line_to),
    ("quadTo", path_quad_to),
    ("cubicTo", path_cubic_to),
    ("close", path_close),
    ("reset", path_reset),
    ("add", path_add),
    ("contours", path_contours),
    ("measure", path_measure),
];

const CONTOUR_METHODS: &[(&str, HostFn)] = &[
    ("positionAndTangent", contour_position_and_tangent),
    ("warp", contour_warp),
    ("extract", contour_extract),
];

const PATH_MEASURE_METHODS: &[(&str, HostFn)] = &[
    ("positionAndTangent", path_measure_position_and_tangent),
    ("warp", path_measure_warp),
    ("extract", path_measure_extract),
];

struct PathTagsInstalled;

fn ensure_path_tags(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<PathTagsInstalled>().is_some() {
        return Ok(());
    }

    install_methods_and_meta_tag(
        vm,
        PATH_USERDATA_TAG,
        PATH_METHODS_KEY,
        PATH_METHODS,
        &[
            ("__index", path_index),
            ("__len", path_len),
            ("__namecall", path_namecall),
        ],
    )?;

    let cmd_mt = vm.create_table()?;
    vm.register_fns(
        &cmd_mt,
        &[("__index", path_command_index), ("__len", path_command_len)],
    )?;
    cmd_mt.set_readonly(vm, true)?;
    super::userdata_tags::install_builtin_tag_metatable(vm, PATH_COMMAND_USERDATA_TAG, &cmd_mt)?;

    install_methods_and_meta_tag(
        vm,
        CONTOUR_MEASURE_USERDATA_TAG,
        CONTOUR_MEASURE_METHODS_KEY,
        CONTOUR_METHODS,
        &[("__index", contour_index), ("__namecall", contour_namecall)],
    )?;
    vm.register_direct_fields::<ScriptedContourMeasure>(
        CONTOUR_MEASURE_USERDATA_TAG,
        &[("length", |m| f64::from(m.measure().length()))],
    )?;

    install_methods_and_meta_tag(
        vm,
        PATH_MEASURE_USERDATA_TAG,
        PATH_MEASURE_METHODS_KEY,
        PATH_MEASURE_METHODS,
        &[
            ("__index", path_measure_index),
            ("__namecall", path_measure_namecall),
        ],
    )?;
    vm.register_direct_fields::<ScriptedPathMeasure>(
        PATH_MEASURE_USERDATA_TAG,
        &[("length", |m| f64::from(m.measure.length()))],
    )?;

    vm.set_app_data(PathTagsInstalled);
    Ok(())
}

/// Maximum resident entries in the per-VM repeated-geometry `Path` cache.
const PATH_CACHE_CAPACITY: usize = 128;
/// Maximum detached backend `RenderPath` handles retained in the per-VM
/// cross-frame recycle pool (covers both same-frame `Path:reset()` bursts and
/// per-frame `Path.new()` churn).
const PATH_POOL_CAPACITY: usize = 512;
/// Maximum verb / point counts eligible for repeated-geometry content caching.
const MAX_CACHED_PATH_VERBS: usize = 64;
const MAX_CACHED_PATH_POINTS: usize = 128;
/// Maximum uploaded raw-path byte size eligible for `PathCache` pool retention
/// so one-off huge paths are freed promptly instead of sitting in the pool.
const MAX_POOLED_PATH_BYTES: usize = 16 * 1024;
/// Maximum `RawPath` backing allocation retained across `Path:reset()` on a
/// drawn scratch `Path`.
const MAX_RETAINED_RAW_PATH_BYTES: usize = 64 * 1024;
/// Direct-mapped 2-hit admission filter size (power of two). Animating paths
/// whose geometry changes every frame never allocate cache keys or evict
/// static cached paths.
const SEEN_HASH_SLOTS: usize = 2048;
/// Maximum LRU tail entries scanned when searching for an unreferenced
/// prior-frame backend path to recycle in place.
const PATH_CACHE_RECYCLE_SCAN: usize = 16;
/// Number of frames an unreferenced `PathCache` tail entry may sit untouched
/// before it is eligible for in-place cross-frame recycling even below capacity.
const STALE_CACHE_RECYCLE_FRAMES: u64 = 4;
const NONE_SLOT: u16 = u16::MAX;

#[inline]
fn norm_f32_bits(value: f32) -> u32 {
    if value == 0.0 { 0 } else { value.to_bits() }
}

/// Fast non-cryptographic 64-bit hash with full Murmur3/SplitMix64 avalanche
/// over raw verbs and normalized point bits (zero heap allocations).
#[inline]
fn hash_raw_path(raw: &RawPath) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |acc: &mut u64, word: u64| {
        *acc ^= word;
        *acc = acc.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        *acc ^= *acc >> 32;
    };
    let verbs = raw.verbs();
    let points = raw.points();
    mix(&mut h, verbs.len() as u64);
    mix(&mut h, points.len() as u64);
    for &verb in verbs {
        mix(&mut h, u64::from(verb as u8));
    }
    for point in points {
        let xy = u64::from(norm_f32_bits(point.x)) | (u64::from(norm_f32_bits(point.y)) << 32);
        mix(&mut h, xy);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^= h >> 33;
    if h == 0 { 1 } else { h }
}

/// Returns `true` when `raw` is already canonical (every non-Move verb belongs
/// to an open contour and no segment is zero-length), so `raw.as_render_path_ref()`
/// is bit-identical to `to_render_raw_path(raw)` + `prune_empty_segments()` with
/// zero intermediate `Vec` allocations.
fn is_clean_render_raw_path(raw: &RawPath) -> bool {
    let mut points = raw.points().iter().copied();
    let mut prev: Option<Vec2D> = None;
    let mut contour_open = false;
    for &verb in raw.verbs() {
        match verb {
            PathVerb::Move => {
                let Some(p) = points.next() else {
                    return false;
                };
                prev = Some(p);
                contour_open = true;
            }
            PathVerb::Line => {
                if !contour_open {
                    return false;
                }
                let (Some(p0), Some(p1)) = (prev, points.next()) else {
                    return false;
                };
                if p1 == p0 {
                    return false;
                }
                prev = Some(p1);
            }
            PathVerb::Quad => {
                if !contour_open {
                    return false;
                }
                let (Some(p0), Some(p1), Some(p2)) = (prev, points.next(), points.next()) else {
                    return false;
                };
                if p2 == p1 && p1 == p0 {
                    return false;
                }
                prev = Some(p2);
            }
            PathVerb::Cubic => {
                if !contour_open {
                    return false;
                }
                let (Some(p0), Some(p1), Some(p2), Some(p3)) =
                    (prev, points.next(), points.next(), points.next())
                else {
                    return false;
                };
                if p3 == p2 && p2 == p1 && p1 == p0 {
                    return false;
                }
                prev = Some(p3);
            }
            PathVerb::Close => {
                if !contour_open {
                    return false;
                }
                contour_open = false;
            }
        }
    }
    points.next().is_none()
}

#[inline]
fn upload_raw_path(render_path: &mut dyn RenderPath, raw: &RawPath) {
    if is_clean_render_raw_path(raw) {
        render_path.add_raw_path(raw.as_render_path_ref());
    } else {
        render_path.add_untrusted_raw_path(&to_render_raw_path(raw));
    }
}

#[inline]
fn uploaded_buffer_bytes(raw: &RawPath) -> (usize, usize) {
    (
        RawPath::bytes_for(raw.verbs().len(), 0),
        RawPath::bytes_for(0, raw.points().len()),
    )
}

pub(super) struct SharedRenderPath {
    pub(super) path: RefCell<Box<dyn RenderPath>>,
    /// Most recent confirmed submission `render_frame_id` in which this backend
    /// path was created, uploaded, or passed to `drawPath` / `clipPath` (`None`
    /// if observed while the submission frame ID was uncertain). Rewinding in
    /// place is only permitted when `Rc::strong_count == 1` and both
    /// `last_used_frame_id` and `current_frame` are confirmed distinct
    /// `Some(prev) != Some(curr)`.
    last_used_frame_id: Cell<Option<u64>>,
    /// Monotonic high-water verb-buffer byte size ever uploaded into `path`
    /// (`RiveRenderPath::rewind`, `RecordingRenderPath::rewind`, and
    /// `SerializingRenderPath::rewind` retain verb and point vector capacities
    /// independently across rewinds).
    peak_verb_bytes: Cell<usize>,
    /// Monotonic high-water point-buffer byte size ever uploaded into `path`.
    peak_point_bytes: Cell<usize>,
    /// VM host memory budget charge for `peak_verb_bytes + peak_point_bytes`,
    /// declared after `path` so the backend handle drops before the budget refunds.
    charge: RefCell<HostMemoryCharge>,
}

impl SharedRenderPath {
    fn new(
        path: Box<dyn RenderPath>,
        frame_id: Option<u64>,
        uploaded_verb_bytes: usize,
        uploaded_point_bytes: usize,
        charge: HostMemoryCharge,
    ) -> Self {
        Self {
            path: RefCell::new(path),
            last_used_frame_id: Cell::new(frame_id),
            peak_verb_bytes: Cell::new(uploaded_verb_bytes),
            peak_point_bytes: Cell::new(uploaded_point_bytes),
            charge: RefCell::new(charge),
        }
    }

    #[inline]
    pub(super) fn mark_used(&self, frame_id: Option<u64>) {
        self.last_used_frame_id.set(frame_id);
    }

    #[inline]
    fn last_used_frame_id(&self) -> Option<u64> {
        self.last_used_frame_id.get()
    }

    #[inline]
    fn peak_bytes(&self) -> usize {
        self.peak_verb_bytes
            .get()
            .saturating_add(self.peak_point_bytes.get())
    }

    #[inline]
    fn budget_has_pool_headroom(&self) -> bool {
        self.charge
            .try_borrow()
            .ok()
            .is_none_or(|charge| charge.budget_has_pool_headroom())
    }

    fn reserve_peak_bytes(
        &self,
        uploaded_verb_bytes: usize,
        uploaded_point_bytes: usize,
        budget: &HostMemoryBudget,
        path_cache: &Rc<RefCell<PathCache>>,
    ) -> Result<usize> {
        let new_peak_verbs = self.peak_verb_bytes.get().max(uploaded_verb_bytes);
        let new_peak_points = self.peak_point_bytes.get().max(uploaded_point_bytes);
        let new_peak = new_peak_verbs.saturating_add(new_peak_points);
        {
            let charge = self
                .charge
                .try_borrow()
                .map_err(|_| Error::runtime("Path is in use"))?;
            if charge.is_attached() && new_peak <= charge.bytes() {
                self.peak_verb_bytes.set(new_peak_verbs);
                self.peak_point_bytes.set(new_peak_points);
                return Ok(new_peak);
            }
        }
        let mut charge = self
            .charge
            .try_borrow_mut()
            .map_err(|_| Error::runtime("Path is in use"))?;
        let needed = new_peak.saturating_sub(charge.bytes());
        let first_attempt = if !charge.is_attached() {
            HostMemoryCharge::from_budget(budget.clone(), new_peak).map(|attached| {
                *charge = attached;
            })
        } else {
            charge.reserve_to(new_peak)
        };
        if let Err(err) = first_attempt {
            drop(charge);
            let evicted = path_cache
                .try_borrow_mut()
                .map(|mut cache| cache.evict_for_budget(needed, budget))
                .unwrap_or_default();
            if evicted.is_empty() {
                return Err(err);
            }
            drop(evicted);
            let mut charge = self
                .charge
                .try_borrow_mut()
                .map_err(|_| Error::runtime("Path is in use"))?;
            if !charge.is_attached() {
                *charge = HostMemoryCharge::from_budget(budget.clone(), new_peak)?;
            } else {
                charge.reserve_to(new_peak)?;
            }
        }
        self.peak_verb_bytes.set(new_peak_verbs);
        self.peak_point_bytes.set(new_peak_points);
        Ok(new_peak)
    }

    #[inline]
    fn can_reuse_in_frame(&self, current_frame: Option<u64>) -> bool {
        matches!(
            (self.last_used_frame_id.get(), current_frame),
            (Some(prev), Some(curr)) if prev != curr
        )
    }
}

fn charge_new_render_path(
    uploaded_bytes: usize,
    budget: &HostMemoryBudget,
    path_cache: &Rc<RefCell<PathCache>>,
) -> Result<HostMemoryCharge> {
    match HostMemoryCharge::from_budget(budget.clone(), uploaded_bytes) {
        Ok(charge) => Ok(charge),
        Err(err) => {
            let evicted = path_cache
                .try_borrow_mut()
                .map(|mut cache| cache.evict_for_budget(uploaded_bytes, budget))
                .unwrap_or_default();
            if evicted.is_empty() {
                return Err(err);
            }
            drop(evicted);
            HostMemoryCharge::from_budget(budget.clone(), uploaded_bytes)
        }
    }
}

struct PathGeometryKey {
    hash: u64,
    verbs: Vec<PathVerb>,
    points_bits: Vec<[u32; 2]>,
    /// VM host memory budget charge for `verbs` + `points_bits`, refunded when
    /// the slot is evicted or dropped.
    charge: HostMemoryCharge,
}

impl PathGeometryKey {
    fn try_from_raw_path(
        hash: u64,
        raw: &RawPath,
        budget: &HostMemoryBudget,
    ) -> Option<Self> {
        let verbs_len = raw.verbs().len();
        let points_len = raw.points().len();
        let key_bytes = RawPath::bytes_for(verbs_len, points_len);
        let limit = budget.limit();
        if budget.used().saturating_add(key_bytes) > limit.saturating_sub(limit / 4) {
            return None;
        }
        let charge = HostMemoryCharge::from_budget(budget.clone(), key_bytes).ok()?;
        let mut verbs = Vec::new();
        verbs.try_reserve_exact(verbs_len).ok()?;
        verbs.extend_from_slice(raw.verbs());
        let mut points_bits = Vec::new();
        points_bits.try_reserve_exact(points_len).ok()?;
        points_bits.extend(
            raw.points()
                .iter()
                .map(|p| [norm_f32_bits(p.x), norm_f32_bits(p.y)]),
        );
        Some(Self {
            hash,
            verbs,
            points_bits,
            charge,
        })
    }

    #[inline]
    fn charge_bytes(&self) -> usize {
        self.charge.bytes()
    }

    #[inline]
    fn matches(&self, raw: &RawPath) -> bool {
        if self.verbs != raw.verbs() {
            return false;
        }
        let points = raw.points();
        if self.points_bits.len() != points.len() {
            return false;
        }
        self.points_bits
            .iter()
            .zip(points.iter())
            .all(|(&[bx, by], p)| bx == norm_f32_bits(p.x) && by == norm_f32_bits(p.y))
    }
}

struct PathCacheSlot {
    key: PathGeometryKey,
    path: Rc<SharedRenderPath>,
    prev: u16,
    next: u16,
    hash_next: u16,
}

enum PathCacheLookup {
    Hit(Rc<SharedRenderPath>),
    Recycled {
        path: Rc<SharedRenderPath>,
        should_admit: bool,
        hash: u64,
    },
    Miss {
        should_admit: bool,
        hash: u64,
    },
}

/// Bounded per-VM repeated-geometry `RenderPath` LRU cache + cross-frame
/// `RenderPath` recycle pool.
///
/// - Repeated static path geometry (e.g. `Path.new()` icons/cards rebuilt every
///   frame) hits in O(1) after a 2-hit admission filter: zero `MakeEmptyPath`,
///   zero `PathRewind`, zero `PathAddRawPath`, and warm backend fill
///   tessellation.
/// - Animating paths rebuilt via same-frame `Path:reset()` bursts or per-frame
///   `Path.new()` recycle prior-frame `RenderPath` handles in place via
///   `rewind()` without emitting `MakeEmptyPath` or `DestroyResource`, and
///   without polluting the repeated-geometry cache.
pub(super) struct PathCache {
    factory_epoch: u64,
    by_hash: HashMap<u64, u16>,
    slots: Vec<Option<PathCacheSlot>>,
    free_slots: Vec<u16>,
    live_count: usize,
    head: u16,
    tail: u16,
    seen_hashes: Vec<u64>,
    seen_hashes_charge: HostMemoryCharge,
    in_flight_frame: Option<u64>,
    in_flight: Vec<Rc<SharedRenderPath>>,
    ready: Vec<(u64, Rc<SharedRenderPath>)>,
}

impl Default for PathCache {
    fn default() -> Self {
        Self {
            factory_epoch: 0,
            by_hash: HashMap::new(),
            slots: Vec::new(),
            free_slots: Vec::new(),
            live_count: 0,
            head: NONE_SLOT,
            tail: NONE_SLOT,
            seen_hashes: Vec::new(),
            seen_hashes_charge: HostMemoryCharge::default(),
            in_flight_frame: None,
            in_flight: Vec::new(),
            ready: Vec::new(),
        }
    }
}

impl PathCache {
    pub(super) fn reset_for_epoch(&mut self, factory_epoch: u64) {
        self.clear();
        self.factory_epoch = factory_epoch;
    }

    pub(super) fn clear(&mut self) {
        self.factory_epoch = 0;
        self.by_hash.clear();
        self.slots.clear();
        self.free_slots.clear();
        self.live_count = 0;
        self.head = NONE_SLOT;
        self.tail = NONE_SLOT;
        self.seen_hashes = Vec::new();
        self.seen_hashes_charge = HostMemoryCharge::default();
        self.in_flight_frame = None;
        self.in_flight.clear();
        self.ready.clear();
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(super) fn resident_count(&self) -> usize {
        self.live_count
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(super) fn pooled_count(&self) -> usize {
        self.in_flight.len().saturating_add(self.ready.len())
    }

    fn drain_for_factory(&mut self, factory_epoch: u64) -> Vec<Rc<SharedRenderPath>> {
        if self.factory_epoch == factory_epoch {
            return Vec::new();
        }
        self.factory_epoch = factory_epoch;
        self.by_hash.clear();
        self.free_slots.clear();
        self.live_count = 0;
        self.head = NONE_SLOT;
        self.tail = NONE_SLOT;
        self.seen_hashes = Vec::new();
        self.seen_hashes_charge = HostMemoryCharge::default();
        self.in_flight_frame = None;
        let mut stale = Vec::with_capacity(
            self.slots
                .len()
                .saturating_add(self.in_flight.len())
                .saturating_add(self.ready.len()),
        );
        for slot in self.slots.drain(..).flatten() {
            stale.push(slot.path);
        }
        stale.extend(self.in_flight.drain(..));
        for (_, path) in self.ready.drain(..) {
            stale.push(path);
        }
        stale
    }

    fn sync_frame(&mut self, curr: u64) -> Vec<Rc<SharedRenderPath>> {
        let mut overflow = Vec::new();
        if self.in_flight_frame != Some(curr) {
            if let Some(prev) = self.in_flight_frame.replace(curr) {
                for path in self.in_flight.drain(..) {
                    if self.ready.len() < PATH_POOL_CAPACITY {
                        self.ready.push((prev, path));
                    } else {
                        overflow.push(path);
                    }
                }
            }
        }
        overflow
    }

    fn unlink_lru(&mut self, idx: u16) {
        let (prev, next) = match self.slots.get_mut(usize::from(idx)) {
            Some(Some(slot)) => {
                let prev = slot.prev;
                let next = slot.next;
                slot.prev = NONE_SLOT;
                slot.next = NONE_SLOT;
                (prev, next)
            }
            _ => return,
        };
        if prev != NONE_SLOT {
            if let Some(Some(prev_slot)) = self.slots.get_mut(usize::from(prev)) {
                prev_slot.next = next;
            }
        } else {
            self.head = next;
        }
        if next != NONE_SLOT {
            if let Some(Some(next_slot)) = self.slots.get_mut(usize::from(next)) {
                next_slot.prev = prev;
            }
        } else {
            self.tail = prev;
        }
    }

    fn push_front_lru(&mut self, idx: u16) {
        let old_head = self.head;
        if let Some(Some(slot)) = self.slots.get_mut(usize::from(idx)) {
            slot.prev = NONE_SLOT;
            slot.next = old_head;
        }
        if old_head != NONE_SLOT {
            if let Some(Some(head_slot)) = self.slots.get_mut(usize::from(old_head)) {
                head_slot.prev = idx;
            }
        } else {
            self.tail = idx;
        }
        self.head = idx;
    }

    fn move_to_front(&mut self, idx: u16) {
        if self.head == idx {
            return;
        }
        self.unlink_lru(idx);
        self.push_front_lru(idx);
    }

    fn unlink_hash(&mut self, hash: u64, target_idx: u16) {
        let Some(&head_idx) = self.by_hash.get(&hash) else {
            return;
        };
        if head_idx == target_idx {
            let next_idx = self
                .slots
                .get(usize::from(target_idx))
                .and_then(|s| s.as_ref())
                .map_or(NONE_SLOT, |s| s.hash_next);
            if next_idx == NONE_SLOT {
                self.by_hash.remove(&hash);
            } else {
                self.by_hash.insert(hash, next_idx);
            }
            return;
        }
        let mut cur = head_idx;
        while cur != NONE_SLOT {
            let next = self
                .slots
                .get(usize::from(cur))
                .and_then(|s| s.as_ref())
                .map_or(NONE_SLOT, |s| s.hash_next);
            if next == target_idx {
                let after = self
                    .slots
                    .get(usize::from(target_idx))
                    .and_then(|s| s.as_ref())
                    .map_or(NONE_SLOT, |s| s.hash_next);
                if let Some(Some(cur_slot)) = self.slots.get_mut(usize::from(cur)) {
                    cur_slot.hash_next = after;
                }
                return;
            }
            cur = next;
        }
    }

    fn remove_slot(&mut self, idx: u16) -> Option<Rc<SharedRenderPath>> {
        let hash = self
            .slots
            .get(usize::from(idx))
            .and_then(|s| s.as_ref())?
            .key
            .hash;
        self.unlink_hash(hash, idx);
        self.unlink_lru(idx);
        let slot = self.slots.get_mut(usize::from(idx))?.take()?;
        self.live_count = self.live_count.saturating_sub(1);
        self.free_slots.push(idx);
        Some(slot.path)
    }

    fn find_slot(&self, hash: u64, raw: &RawPath) -> Option<u16> {
        let mut cur = *self.by_hash.get(&hash)?;
        while cur != NONE_SLOT {
            let slot = self.slots.get(usize::from(cur))?.as_ref()?;
            if slot.key.matches(raw) {
                return Some(cur);
            }
            cur = slot.hash_next;
        }
        None
    }

    fn take_recyclable_from_pool(
        &mut self,
        current_frame: Option<u64>,
    ) -> (Option<Rc<SharedRenderPath>>, Vec<Rc<SharedRenderPath>>) {
        let Some(curr) = current_frame else {
            return (None, Vec::new());
        };
        let mut overflow = self.sync_frame(curr);
        while let Some((frame, rp)) = self.ready.pop() {
            if Rc::strong_count(&rp) != 1 {
                overflow.push(rp);
                continue;
            }
            if frame != curr && rp.can_reuse_in_frame(Some(curr)) {
                return (Some(rp), overflow);
            }
            if frame == curr
                && self.in_flight.len().saturating_add(self.ready.len()) < PATH_POOL_CAPACITY
            {
                self.in_flight.push(rp);
            } else {
                overflow.push(rp);
            }
        }
        (None, overflow)
    }

    fn lookup_geometry_hit(
        &mut self,
        factory_epoch: u64,
        raw: &RawPath,
        current_frame: Option<u64>,
        budget: &HostMemoryBudget,
    ) -> (Option<Rc<SharedRenderPath>>, bool, u64, Vec<Rc<SharedRenderPath>>) {
        let stale = self.drain_for_factory(factory_epoch);
        let cacheable =
            raw.verbs().len() <= MAX_CACHED_PATH_VERBS && raw.points().len() <= MAX_CACHED_PATH_POINTS;
        if !cacheable {
            return (None, false, 0, stale);
        }
        let hash = hash_raw_path(raw);
        if let Some(idx) = self.find_slot(hash, raw) {
            self.move_to_front(idx);
            if let Some(Some(slot)) = self.slots.get(usize::from(idx)) {
                slot.path.mark_used(current_frame);
                return (Some(Rc::clone(&slot.path)), false, hash, stale);
            }
        }
        if self.seen_hashes.is_empty() {
            let filter_bytes = super::host_memory_budget::bytes_of::<u64>(SEEN_HASH_SLOTS);
            let limit = budget.limit();
            if budget.used().saturating_add(filter_bytes) > limit.saturating_sub(limit / 4) {
                return (None, false, hash, stale);
            }
            let Ok(charge) = HostMemoryCharge::from_budget(budget.clone(), filter_bytes) else {
                return (None, false, hash, stale);
            };
            let mut filter = Vec::new();
            if filter.try_reserve_exact(SEEN_HASH_SLOTS).is_err() {
                return (None, false, hash, stale);
            }
            filter.resize(SEEN_HASH_SLOTS, 0);
            self.seen_hashes = filter;
            self.seen_hashes_charge = charge;
        }
        let seen_idx = (hash as usize) & (SEEN_HASH_SLOTS - 1);
        let should_admit = match self.seen_hashes.get_mut(seen_idx) {
            Some(slot) if *slot == hash => true,
            Some(slot) => {
                *slot = hash;
                false
            }
            None => false,
        };
        (None, should_admit, hash, stale)
    }

    fn take_recyclable(
        &mut self,
        factory_epoch: u64,
        current_frame: Option<u64>,
        allow_capacity_evict: bool,
    ) -> (Option<Rc<SharedRenderPath>>, Vec<Rc<SharedRenderPath>>) {
        let mut to_drop = self.drain_for_factory(factory_epoch);
        let (pooled, overflow) = self.take_recyclable_from_pool(current_frame);
        to_drop.extend(overflow);
        if pooled.is_some() {
            return (pooled, to_drop);
        }
        if let Some(curr) = current_frame {
            let at_capacity = allow_capacity_evict && self.live_count >= PATH_CACHE_CAPACITY;
            let mut cur = self.tail;
            for _ in 0..PATH_CACHE_RECYCLE_SCAN {
                if cur == NONE_SLOT {
                    break;
                }
                let (prev_slot, recyclable) = match self.slots.get(usize::from(cur)) {
                    Some(Some(slot)) => {
                        let eligible = Rc::strong_count(&slot.path) == 1
                            && match slot.path.last_used_frame_id() {
                                Some(prev_frame) if prev_frame != curr => {
                                    at_capacity
                                        || curr.saturating_sub(prev_frame)
                                            >= STALE_CACHE_RECYCLE_FRAMES
                                }
                                _ => false,
                            };
                        (slot.prev, eligible)
                    }
                    _ => break,
                };
                if recyclable && let Some(path) = self.remove_slot(cur) {
                    return (Some(path), to_drop);
                }
                cur = prev_slot;
            }
        }
        (None, to_drop)
    }

    fn lookup_or_take_recyclable(
        &mut self,
        factory_epoch: u64,
        raw: &RawPath,
        current_frame: Option<u64>,
        budget: &HostMemoryBudget,
    ) -> (PathCacheLookup, Vec<Rc<SharedRenderPath>>) {
        let (hit, should_admit, hash, mut to_drop) =
            self.lookup_geometry_hit(factory_epoch, raw, current_frame, budget);
        if let Some(path) = hit {
            return (PathCacheLookup::Hit(path), to_drop);
        }
        let (recycled, more_drop) =
            self.take_recyclable(factory_epoch, current_frame, should_admit);
        to_drop.extend(more_drop);
        match recycled {
            Some(path) => (
                PathCacheLookup::Recycled {
                    path,
                    should_admit,
                    hash,
                },
                to_drop,
            ),
            None => (PathCacheLookup::Miss { should_admit, hash }, to_drop),
        }
    }

    /// Evicts cached geometry keys, admission-filter storage, and unreferenced
    /// pooled backend paths until at least `needed_bytes` of VM host memory
    /// budget headroom are freed, returning dropped paths so the caller drops
    /// them outside the cache borrow.
    pub(super) fn evict_for_budget(
        &mut self,
        needed_bytes: usize,
        budget: &HostMemoryBudget,
    ) -> Vec<Rc<SharedRenderPath>> {
        let deficit = needed_bytes.saturating_sub(budget.limit().saturating_sub(budget.used()));
        if deficit == 0 {
            return Vec::new();
        }
        let mut evicted = Vec::new();
        let mut freed = 0usize;

        while freed < deficit {
            let Some((_, rp)) = self.ready.pop() else {
                break;
            };
            if Rc::strong_count(&rp) == 1 {
                freed = freed.saturating_add(rp.peak_bytes());
            }
            evicted.push(rp);
        }

        let mut cur = self.tail;
        while freed < deficit && cur != NONE_SLOT {
            let (prev_slot, key_bytes, path_bytes) = match self.slots.get(usize::from(cur)) {
                Some(Some(slot)) => (
                    slot.prev,
                    slot.key.charge_bytes(),
                    if Rc::strong_count(&slot.path) == 1 {
                        slot.path.peak_bytes()
                    } else {
                        0
                    },
                ),
                _ => break,
            };
            if let Some(rp) = self.remove_slot(cur) {
                // Dropping the slot immediately refunds `key_bytes` even when
                // `rp` still has a live `ScriptedPath` owner.
                freed = freed.saturating_add(key_bytes).saturating_add(path_bytes);
                evicted.push(rp);
            }
            cur = prev_slot;
        }

        if freed < deficit && !self.seen_hashes.is_empty() {
            freed = freed.saturating_add(self.seen_hashes_charge.bytes());
            self.seen_hashes = Vec::new();
            self.seen_hashes_charge = HostMemoryCharge::default();
        }

        while freed < deficit {
            let Some(rp) = self.in_flight.pop() else {
                break;
            };
            if Rc::strong_count(&rp) == 1 {
                freed = freed.saturating_add(rp.peak_bytes());
            }
            evicted.push(rp);
        }

        evicted
    }

    fn retire_path(
        &mut self,
        factory_epoch: u64,
        frame_id: u64,
        path: Rc<SharedRenderPath>,
    ) -> Option<Rc<SharedRenderPath>> {
        if factory_epoch == 0
            || self.factory_epoch != factory_epoch
            || Rc::strong_count(&path) != 1
            || path.peak_bytes() > MAX_POOLED_PATH_BYTES
            || !path.budget_has_pool_headroom()
        {
            return Some(path);
        }
        if self.in_flight.len().saturating_add(self.ready.len()) >= PATH_POOL_CAPACITY {
            return Some(path);
        }
        if self.in_flight_frame.is_none() {
            self.in_flight_frame = Some(frame_id);
            self.in_flight.push(path);
        } else if self.in_flight_frame == Some(frame_id) {
            self.in_flight.push(path);
        } else {
            self.ready.push((frame_id, path));
        }
        None
    }

    fn insert(
        &mut self,
        factory_epoch: u64,
        hash: u64,
        raw: &RawPath,
        path: Rc<SharedRenderPath>,
        budget: &HostMemoryBudget,
    ) -> (bool, Vec<Rc<SharedRenderPath>>) {
        let mut to_drop = self.drain_for_factory(factory_epoch);
        if path.peak_bytes() > MAX_POOLED_PATH_BYTES || !path.budget_has_pool_headroom() {
            return (false, to_drop);
        }
        if let Some(existing_idx) = self.find_slot(hash, raw) {
            if let Some(Some(slot)) = self.slots.get_mut(usize::from(existing_idx)) {
                let prev = std::mem::replace(&mut slot.path, path);
                if let Some(frame_id) = prev.last_used_frame_id() {
                    if let Some(rejected) = self.retire_path(factory_epoch, frame_id, prev) {
                        to_drop.push(rejected);
                    }
                } else {
                    to_drop.push(prev);
                }
            }
            self.move_to_front(existing_idx);
            return (true, to_drop);
        }
        let Some(key) = PathGeometryKey::try_from_raw_path(hash, raw, budget) else {
            return (false, to_drop);
        };
        let idx = if let Some(idx) = self.free_slots.pop() {
            idx
        } else if self.slots.len() < PATH_CACHE_CAPACITY
            && let Ok(next_idx) = u16::try_from(self.slots.len())
        {
            self.slots.push(None);
            next_idx
        } else {
            let tail = self.tail;
            if let Some(evicted) = self.remove_slot(tail) {
                if let Some(frame_id) = evicted.last_used_frame_id() {
                    if let Some(rejected) = self.retire_path(factory_epoch, frame_id, evicted) {
                        to_drop.push(rejected);
                    }
                } else {
                    to_drop.push(evicted);
                }
            }
            match self.free_slots.pop() {
                Some(idx) => idx,
                None => {
                    to_drop.push(path);
                    return (false, to_drop);
                }
            }
        };
        let hash_next = self.by_hash.insert(hash, idx).unwrap_or(NONE_SLOT);
        if let Some(slot_ref) = self.slots.get_mut(usize::from(idx)) {
            *slot_ref = Some(PathCacheSlot {
                key,
                path,
                prev: NONE_SLOT,
                next: NONE_SLOT,
                hash_next,
            });
            self.live_count = self.live_count.saturating_add(1);
            self.push_front_lru(idx);
        }
        (true, to_drop)
    }
}

/// Host bytes a path is charged: its two `RawPath` buffers at `capacity`
/// (verbs, points) plus the render path the renderer builds from the same
/// commands at draw, counted as one copy of its `len` commands.
fn path_bytes(capacity: (usize, usize), len: (usize, usize)) -> usize {
    RawPath::bytes_for(capacity.0, capacity.1).saturating_add(RawPath::bytes_for(len.0, len.1))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NonFinitePointCache {
    Unknown,
    AllFinite,
    FirstNonFinite(usize),
}

pub(super) struct ScriptedPath {
    pub(super) raw_path: RawPath,
    dirty: bool,
    non_finite_cache: Cell<NonFinitePointCache>,
    render_path: Option<Rc<SharedRenderPath>>,
    shared_cached: bool,
    factory_epoch: u64,
    path_cache: Option<Rc<RefCell<PathCache>>>,
    charge: HostMemoryCharge,
}

impl Drop for ScriptedPath {
    fn drop(&mut self) {
        let Some(render_path) = self.render_path.take() else {
            return;
        };
        if self.factory_epoch == 0 {
            return;
        }
        if Rc::strong_count(&render_path) == 1
            && render_path.peak_bytes() <= MAX_POOLED_PATH_BYTES
            && render_path.budget_has_pool_headroom()
            && let Some(frame_id) = render_path.last_used_frame_id()
            && let Some(pool) = self.path_cache.as_ref()
            && let Ok(mut cache) = pool.try_borrow_mut()
        {
            if let Some(rejected) = cache.retire_path(self.factory_epoch, frame_id, render_path) {
                drop(cache);
                drop(rejected);
            }
        }
    }
}

impl ScriptedPath {
    fn new() -> Self {
        Self {
            raw_path: RawPath::default(),
            dirty: true,
            non_finite_cache: Cell::new(NonFinitePointCache::AllFinite),
            render_path: None,
            shared_cached: false,
            factory_epoch: 0,
            path_cache: None,
            charge: HostMemoryCharge::default(),
        }
    }

    /// A path built by host code; it is charged when it is handed to a
    /// script (`create_scripted_path`, [`Self::charged`]).
    pub(super) fn from_render_raw_path(raw_path: RenderRawPath) -> Self {
        Self {
            raw_path: from_render_raw_path(&raw_path),
            dirty: true,
            non_finite_cache: Cell::new(NonFinitePointCache::Unknown),
            render_path: None,
            shared_cached: false,
            factory_epoch: 0,
            path_cache: None,
            charge: HostMemoryCharge::default(),
        }
    }

    fn verb_and_point_counts(&self) -> (usize, usize) {
        (self.raw_path.verbs().len(), self.raw_path.points().len())
    }

    /// Makes room for `verbs` more verbs and `points` more points: charges
    /// the buffers at the capacity they grow to (doubling, so pushes stay
    /// amortized) before reserving exactly that, so the commands that
    /// follow append without reallocating. Running out of memory is an
    /// error, not an abort.
    #[allow(dead_code)]
    pub(super) fn reserve(&mut self, lua: &Lua, verbs: usize, points: usize) -> Result<()> {
        lua.with_vm(|vm| self.reserve_vm(vm, verbs, points))
    }

    pub(super) fn reserve_vm(
        &mut self,
        vm: &mut vm::Vm,
        verbs: usize,
        points: usize,
    ) -> Result<()> {
        let (current_verbs, current_points) = self.verb_and_point_counts();
        let (verb_capacity, point_capacity) = self.raw_path.capacity();
        let len = (
            current_verbs.saturating_add(verbs),
            current_points.saturating_add(points),
        );
        let needs_grow = len.0 > verb_capacity || len.1 > point_capacity;
        let capacity = if needs_grow {
            (
                grown_capacity(verb_capacity, current_verbs, verbs),
                grown_capacity(point_capacity, current_points, points),
            )
        } else {
            (verb_capacity, point_capacity)
        };
        let required_bytes = if self.render_path.is_some() {
            RawPath::bytes_for(capacity.0, capacity.1)
        } else {
            path_bytes(capacity, len)
        };
        if !needs_grow && self.charge.is_attached() && required_bytes <= self.charge.bytes() {
            return Ok(());
        }
        self.charge.attach_vm(vm)?;
        self.charge.reserve_to(required_bytes)?;
        if needs_grow {
            self.raw_path
                .try_reserve(capacity.0, capacity.1)
                .map_err(|_| Error::runtime("not enough memory"))?;
        }
        Ok(())
    }

    #[cfg(test)]
    fn charge_current(&mut self, lua: &Lua) -> Result<()> {
        self.reserve(lua, 0, 0)
    }

    fn charge_current_vm(&mut self, vm: &mut vm::Vm) -> Result<()> {
        self.reserve_vm(vm, 0, 0)
    }

    pub(super) fn mark_dirty(&mut self) {
        self.dirty = true;
        self.non_finite_cache.set(NonFinitePointCache::Unknown);
    }

    fn mark_dirty_with_finite(&mut self, added_finite: bool) {
        self.dirty = true;
        if !added_finite && self.non_finite_cache.get() == NonFinitePointCache::AllFinite {
            self.non_finite_cache.set(NonFinitePointCache::Unknown);
        }
    }

    /// The first point that is not finite, written out.
    pub(super) fn non_finite_point(&self) -> Option<String> {
        match self.non_finite_cache.get() {
            NonFinitePointCache::AllFinite => return None,
            NonFinitePointCache::FirstNonFinite(index) => {
                if let Some(point) = self.raw_path.points().get(index)
                    && (!point.x.is_finite() || !point.y.is_finite())
                {
                    return Some(format!("({}, {})", point.x, point.y));
                }
            }
            NonFinitePointCache::Unknown => {}
        }
        if let Some((index, point)) = self
            .raw_path
            .points()
            .iter()
            .enumerate()
            .find(|(_, point)| !point.x.is_finite() || !point.y.is_finite())
        {
            self.non_finite_cache
                .set(NonFinitePointCache::FirstNonFinite(index));
            Some(format!("({}, {})", point.x, point.y))
        } else {
            self.non_finite_cache.set(NonFinitePointCache::AllFinite);
            None
        }
    }

    pub(super) fn render_path(
        &mut self,
        factory: &mut dyn RenderFactory,
        render_frame_id: Option<u64>,
        factory_epoch: u64,
        path_cache: &Rc<RefCell<PathCache>>,
        budget: &HostMemoryBudget,
    ) -> Result<Rc<SharedRenderPath>> {
        let factory_changed = self.render_path.is_some()
            && (factory_epoch == 0 || self.factory_epoch != factory_epoch);
        if !self.dirty && !factory_changed {
            if let Some(ref existing) = self.render_path {
                // Record the latest frame that drew/clipped this cached backend
                // path (including `None` when uncertain) so a mutation later in
                // the same frame — or after uncertain availability recovers —
                // allocates/recycles another RenderPath instead of rewinding an
                // in-flight draw.
                existing.mark_used(render_frame_id);
                return Ok(Rc::clone(existing));
            }
        }

        // Keep `self.dirty = true` until the replacement backend path is
        // fully built so an unwind inside `factory.make_empty_render_path()`
        // cannot strand the path clean with `render_path == None`.
        self.dirty = true;
        let (uploaded_verb_bytes, uploaded_point_bytes) = uploaded_buffer_bytes(&self.raw_path);
        let uploaded_bytes = uploaded_verb_bytes.saturating_add(uploaded_point_bytes);
        let (cap_verbs, cap_points) = self.raw_path.capacity();
        let raw_cap_bytes = RawPath::bytes_for(cap_verbs, cap_points);
        let prev_self_charge = self.charge.bytes();
        // Transfer the anticipated render-copy bytes from `self.charge` to the
        // `SharedRenderPath` that owns the backend copy so drawn paths are not
        // double-charged while retained cached/pooled backend paths keep their
        // own `HostMemoryCharge` even after `ScriptedPath` is collected.
        let _ = self.charge.set(raw_cap_bytes);

        if factory_epoch != 0 {
            if self
                .path_cache
                .as_ref()
                .is_none_or(|existing| !Rc::ptr_eq(existing, path_cache))
            {
                self.path_cache = Some(Rc::clone(path_cache));
            }

            let allocate_fresh_cached = |this: &mut Self,
                                         factory: &mut dyn RenderFactory,
                                         should_admit: bool,
                                         hash: u64|
             -> Result<Rc<SharedRenderPath>> {
                let rp_charge = match charge_new_render_path(uploaded_bytes, budget, path_cache) {
                    Ok(charge) => charge,
                    Err(err) => {
                        let _ = this.charge.set(prev_self_charge);
                        return Err(err);
                    }
                };
                let mut path = factory.make_empty_render_path();
                path.fill_rule(FillRule::Clockwise);
                upload_raw_path(&mut *path, &this.raw_path);
                let shared = Rc::new(SharedRenderPath::new(
                    path,
                    render_frame_id,
                    uploaded_verb_bytes,
                    uploaded_point_bytes,
                    rp_charge,
                ));
                let admitted = if should_admit {
                    let (admitted, evicted) = path_cache
                        .try_borrow_mut()
                        .map(|mut cache| {
                            cache.insert(
                                factory_epoch,
                                hash,
                                &this.raw_path,
                                Rc::clone(&shared),
                                budget,
                            )
                        })
                        .unwrap_or((false, Vec::new()));
                    drop(evicted);
                    admitted
                } else {
                    false
                };
                this.render_path = Some(Rc::clone(&shared));
                this.shared_cached = admitted;
                this.factory_epoch = factory_epoch;
                this.dirty = false;
                Ok(shared)
            };

            let old = self.render_path.take();
            let old_reusable_in_place = !factory_changed
                && old.as_ref().is_some_and(|rp| {
                    Rc::strong_count(rp) == 1 && rp.can_reuse_in_frame(render_frame_id)
                });

            if old_reusable_in_place {
                let (hit, should_admit, hash, stale) = path_cache
                    .try_borrow_mut()
                    .map(|mut cache| {
                        cache.lookup_geometry_hit(
                            factory_epoch,
                            &self.raw_path,
                            render_frame_id,
                            budget,
                        )
                    })
                    .unwrap_or((None, false, 0, Vec::new()));
                drop(stale);

                if let Some(hit_rp) = hit {
                    if let Some(old_rp) = old
                        && old_rp.peak_bytes() <= MAX_POOLED_PATH_BYTES
                        && old_rp.budget_has_pool_headroom()
                        && let Some(old_frame) = old_rp.last_used_frame_id()
                        && let Ok(mut cache) = path_cache.try_borrow_mut()
                    {
                        let rejected = cache.retire_path(factory_epoch, old_frame, old_rp);
                        drop(cache);
                        drop(rejected);
                    }
                    self.render_path = Some(Rc::clone(&hit_rp));
                    self.shared_cached = true;
                    self.factory_epoch = factory_epoch;
                    self.dirty = false;
                    return Ok(hit_rp);
                }

                if let Some(reused) = old {
                    if reused
                        .reserve_peak_bytes(
                            uploaded_verb_bytes,
                            uploaded_point_bytes,
                            budget,
                            path_cache,
                        )
                        .is_ok()
                    {
                        {
                            let mut rp = crate::SafeRefCell::safe_borrow_mut(&reused.path)?;
                            rp.rewind();
                            upload_raw_path(&mut **rp, &self.raw_path);
                        }
                        reused.mark_used(render_frame_id);
                        let admitted = if should_admit {
                            let (admitted, evicted) = path_cache
                                .try_borrow_mut()
                                .map(|mut cache| {
                                    cache.insert(
                                        factory_epoch,
                                        hash,
                                        &self.raw_path,
                                        Rc::clone(&reused),
                                        budget,
                                    )
                                })
                                .unwrap_or((false, Vec::new()));
                            drop(evicted);
                            admitted
                        } else {
                            false
                        };
                        self.render_path = Some(Rc::clone(&reused));
                        self.shared_cached = admitted;
                        self.factory_epoch = factory_epoch;
                        self.dirty = false;
                        return Ok(reused);
                    }
                    // Combined verb/point peaks on `reused` exceeded the VM
                    // budget; drop the exclusively owned handle to refund its
                    // charge and retry with a fresh RenderPath sized strictly
                    // for this upload.
                    drop(reused);
                    return allocate_fresh_cached(self, factory, should_admit, hash);
                }
            } else if let Some(old_rp) = old {
                if !factory_changed
                    && Rc::strong_count(&old_rp) == 1
                    && old_rp.peak_bytes() <= MAX_POOLED_PATH_BYTES
                    && old_rp.budget_has_pool_headroom()
                    && let Some(old_frame) = old_rp.last_used_frame_id()
                    && let Ok(mut cache) = path_cache.try_borrow_mut()
                {
                    let rejected = cache.retire_path(factory_epoch, old_frame, old_rp);
                    drop(cache);
                    drop(rejected);
                }
            }

            let (lookup, stale) = path_cache
                .try_borrow_mut()
                .map(|mut cache| {
                    cache.lookup_or_take_recyclable(
                        factory_epoch,
                        &self.raw_path,
                        render_frame_id,
                        budget,
                    )
                })
                .unwrap_or((
                    PathCacheLookup::Miss {
                        should_admit: false,
                        hash: 0,
                    },
                    Vec::new(),
                ));
            drop(stale);

            match lookup {
                PathCacheLookup::Hit(hit_rp) => {
                    self.render_path = Some(Rc::clone(&hit_rp));
                    self.shared_cached = true;
                    self.factory_epoch = factory_epoch;
                    self.dirty = false;
                    return Ok(hit_rp);
                }
                PathCacheLookup::Recycled {
                    path: recycled,
                    should_admit,
                    hash,
                } => {
                    if recycled
                        .reserve_peak_bytes(
                            uploaded_verb_bytes,
                            uploaded_point_bytes,
                            budget,
                            path_cache,
                        )
                        .is_ok()
                    {
                        {
                            let mut rp = crate::SafeRefCell::safe_borrow_mut(&recycled.path)?;
                            rp.rewind();
                            upload_raw_path(&mut **rp, &self.raw_path);
                        }
                        recycled.mark_used(render_frame_id);
                        let admitted = if should_admit {
                            let (admitted, evicted) = path_cache
                                .try_borrow_mut()
                                .map(|mut cache| {
                                    cache.insert(
                                        factory_epoch,
                                        hash,
                                        &self.raw_path,
                                        Rc::clone(&recycled),
                                        budget,
                                    )
                                })
                                .unwrap_or((false, Vec::new()));
                            drop(evicted);
                            admitted
                        } else {
                            false
                        };
                        self.render_path = Some(Rc::clone(&recycled));
                        self.shared_cached = admitted;
                        self.factory_epoch = factory_epoch;
                        self.dirty = false;
                        return Ok(recycled);
                    }
                    // Drop the incompatible pooled handle (refunding its charge)
                    // and fall back to a fresh RenderPath sized strictly for
                    // the current upload.
                    drop(recycled);
                    return allocate_fresh_cached(self, factory, should_admit, hash);
                }
                PathCacheLookup::Miss { should_admit, hash } => {
                    return allocate_fresh_cached(self, factory, should_admit, hash);
                }
            }
        }

        // Fallback when no persistent factory epoch is installed (`factory_epoch == 0`).
        self.render_path = None;
        self.shared_cached = false;
        let rp_charge = match charge_new_render_path(uploaded_bytes, budget, path_cache) {
            Ok(charge) => charge,
            Err(err) => {
                let _ = self.charge.set(prev_self_charge);
                return Err(err);
            }
        };
        let mut path = factory.make_empty_render_path();
        path.fill_rule(FillRule::Clockwise);
        upload_raw_path(&mut *path, &self.raw_path);
        let shared = Rc::new(SharedRenderPath::new(
            path,
            render_frame_id,
            uploaded_verb_bytes,
            uploaded_point_bytes,
            rp_charge,
        ));
        self.render_path = Some(Rc::clone(&shared));
        self.factory_epoch = 0;
        self.dirty = false;
        Ok(shared)
    }

    fn command(&self, lua_index: i64) -> ScriptedPathCommand {
        let Some(verb_index) = lua_index
            .checked_sub(1)
            .and_then(|index| usize::try_from(index).ok())
        else {
            return ScriptedPathCommand::none();
        };
        let Some(verb) = self.raw_path.verbs().get(verb_index).copied() else {
            return ScriptedPathCommand::none();
        };

        let point_index = self
            .raw_path
            .verbs()
            .iter()
            .take(verb_index)
            .map(|verb| path_verb_to_point_count(*verb))
            .fold(0_usize, usize::saturating_add);
        let point_count = path_verb_to_point_count(verb);
        let points = self
            .raw_path
            .points()
            .iter()
            .skip(point_index)
            .take(point_count)
            .copied()
            .collect();

        ScriptedPathCommand {
            command_type: match verb {
                PathVerb::Move => "moveTo",
                PathVerb::Line => "lineTo",
                PathVerb::Quad => "quadTo",
                PathVerb::Cubic => "cubicTo",
                PathVerb::Close => "close",
            },
            points,
        }
    }
}

struct ScriptedPathCommand {
    command_type: &'static str,
    points: Vec<Vec2D>,
}

impl ScriptedPathCommand {
    fn none() -> Self {
        Self {
            command_type: "none",
            points: Vec::new(),
        }
    }
}

#[cfg(test)]
pub(super) fn create_scripted_path(lua: &Lua, mut path: ScriptedPath) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_path_tags(vm).map_err(Error::from))?;
    path.charge_current(lua)?;
    lua.create_tagged_userdata(path, PATH_USERDATA_TAG)
}

pub(super) fn create_scripted_path_vm(
    vm: &mut vm::Vm,
    mut path: ScriptedPath,
) -> std::result::Result<vm::AnyUserData, HostError> {
    ensure_path_tags(vm)?;
    path.charge_current_vm(vm).map_err(Error::into_host)?;
    super::userdata_tags::create_tagged_userdata_vm(vm, path, PATH_USERDATA_TAG)
}

fn check_path(
    ctx: &mut HostCtx<'_>,
    n: usize,
) -> std::result::Result<Rc<RefCell<ScriptedPath>>, HostError> {
    match ctx.to_userdata_tagged::<ScriptedPath>(n, PATH_USERDATA_TAG) {
        Some(cell) => Ok(cell),
        None => Err(ctx.type_error(n, "Path")),
    }
}

fn path_new(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let path = ScriptedPath::new();
    ctx.push_userdata_tagged(path, PATH_USERDATA_TAG)?;
    Ok(1)
}

fn path_len(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_path(ctx, 1)?;
    let len = cell
        .try_borrow()
        .map_err(|_| HostError::new("Path is in use"))?
        .raw_path
        .verbs()
        .len();
    ctx.push(len as f64)?;
    Ok(1)
}

fn path_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_path(ctx, 1)?;
    let key = ctx.value(2)?;
    let numeric = match &key {
        vm::Value::Integer(index) => Some(*index),
        // C++ uses luaL_checkinteger, whose Luau implementation converts the
        // number to an integer rather than requiring a mathematically integral
        // value.
        vm::Value::Number(index) => Some(*index as i64),
        vm::Value::String(_) => None,
        _ => return Err(HostError::raw("Path index must be a string or number")),
    };
    if let Some(index) = numeric {
        let command = cell
            .try_borrow()
            .map_err(|_| HostError::new("Path is in use"))?
            .command(index);
        ctx.push_userdata_tagged(command, PATH_COMMAND_USERDATA_TAG)?;
        return Ok(1);
    }
    if let Ok(vm::Value::Table(methods)) = ctx.named_registry_value(PATH_METHODS_KEY) {
        let value: vm::Value = methods.raw_get(ctx, key)?;
        ctx.push(value)?;
    } else {
        ctx.push(vm::Value::Nil)?;
    }
    Ok(1)
}

#[inline(never)]
fn path_verb_op(ctx: &mut HostCtx<'_>, op: u8) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path(ctx, 1)?;
        match op {
            0 | 1 => {
                let point = ctx.check_vector(2)?;
                let mut this = borrow_tagged_mut(&cell, "Path")?;
                let (v, p) = if op == 0 { (1, 1) } else { (2, 2) };
                this.reserve_vm(ctx, v, p).map_err(Error::into_host)?;
                if op == 0 {
                    this.raw_path.move_to(point[0], point[1]);
                } else {
                    this.raw_path.line_to(point[0], point[1]);
                }
                this.mark_dirty_with_finite(point[0].is_finite() && point[1].is_finite());
            }
            2 => {
                let control = ctx.check_vector(2)?;
                let point = ctx.check_vector(3)?;
                let mut this = borrow_tagged_mut(&cell, "Path")?;
                this.reserve_vm(ctx, 2, 3).map_err(Error::into_host)?;
                this.raw_path
                    .quad_to(control[0], control[1], point[0], point[1]);
                this.mark_dirty_with_finite(
                    control[0].is_finite()
                        && control[1].is_finite()
                        && point[0].is_finite()
                        && point[1].is_finite(),
                );
            }
            3 => {
                let out = ctx.check_vector(2)?;
                let inn = ctx.check_vector(3)?;
                let point = ctx.check_vector(4)?;
                let mut this = borrow_tagged_mut(&cell, "Path")?;
                this.reserve_vm(ctx, 2, 4).map_err(Error::into_host)?;
                this.raw_path
                    .cubic_to(out[0], out[1], inn[0], inn[1], point[0], point[1]);
                this.mark_dirty_with_finite(
                    out[0].is_finite()
                        && out[1].is_finite()
                        && inn[0].is_finite()
                        && inn[1].is_finite()
                        && point[0].is_finite()
                        && point[1].is_finite(),
                );
            }
            4 => {
                let mut this = borrow_tagged_mut(&cell, "Path")?;
                this.reserve_vm(ctx, 1, 0).map_err(Error::into_host)?;
                this.raw_path.close();
                this.mark_dirty_with_finite(true);
            }
            _ => {
                let mut this = borrow_tagged_mut(&cell, "Path")?;
                if this.render_path.is_some()
                    && this.raw_path.heap_bytes() <= MAX_RETAINED_RAW_PATH_BYTES
                {
                    // Drawn scratch paths keep their already-charged `RawPath`
                    // backing capacity across `:reset()` so subsequent draw
                    // commands reuse buffers without reallocating or touching
                    // `HostMemoryBudget`.
                    this.raw_path.rewind();
                } else {
                    // Undrawn paths (and oversized spikes) release capacity and
                    // refund `RawPath`'s host memory charge (any live
                    // `SharedRenderPath` keeps its own backend charge).
                    this.raw_path.reset();
                    this.charge.set(0).map_err(Error::into_host)?;
                }
                this.dirty = true;
                this.non_finite_cache.set(NonFinitePointCache::AllFinite);
            }
        }
        Ok(0)
    })
}

fn path_move_to(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    path_verb_op(ctx, 0)
}
fn path_line_to(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    path_verb_op(ctx, 1)
}
fn path_quad_to(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    path_verb_op(ctx, 2)
}
fn path_cubic_to(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    path_verb_op(ctx, 3)
}
fn path_close(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    path_verb_op(ctx, 4)
}
fn path_reset(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    path_verb_op(ctx, 5)
}

fn path_add(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let this_cell = check_path(ctx, 1)?;
        let other_cell = ctx
            .to_userdata_tagged::<ScriptedPath>(2, PATH_USERDATA_TAG)
            .ok_or_else(|| HostError::raw("Path.add expects a Path"))?;
        let transform = if ctx.top() < 3 {
            None
        } else if let Some(matrix_cell) =
            ctx.to_userdata_tagged::<ScriptedMat2D>(3, MAT2D_USERDATA_TAG)
        {
            let [a, b, c, d, x, y] = matrix_cell
                .try_borrow()
                .map_err(|_| HostError::new("Mat2D is in use"))?
                .0
                .0;
            Some(Mat2D::new(a, b, c, d, x, y))
        } else {
            return Err(HostError::raw("Path.add transform must be a Mat2D"));
        };

        let mut this = this_cell
            .try_borrow_mut()
            .map_err(|_| HostError::new("Path is in use"))?;
        if Rc::ptr_eq(&this_cell, &other_cell) {
            // Doubles the path (`add_self_path` copies it first; the
            // copy is transient and no larger than the charge).
            let (verbs, points) = this.verb_and_point_counts();
            this.reserve_vm(ctx, verbs, points)
                .map_err(|e| HostError::raw(e.to_string()))?;
            this.raw_path.add_self_path(transform.as_ref());
        } else {
            let other = other_cell
                .try_borrow()
                .map_err(|_| HostError::new("Path is in use"))?;
            let (verbs, points) = other.verb_and_point_counts();
            this.reserve_vm(ctx, verbs, points)
                .map_err(|e| HostError::raw(e.to_string()))?;
            this.raw_path.add_path(&other.raw_path, transform.as_ref());
        }
        this.mark_dirty();
        Ok(0)
    })
}

fn host_charge_vm(
    vm: &mut vm::Vm,
    bytes: usize,
) -> std::result::Result<HostMemoryCharge, HostError> {
    let mut charge = HostMemoryCharge::default();
    charge
        .attach_vm(vm)
        .and_then(|()| charge.reserve_to(bytes))
        .map_err(|e| HostError::raw(e.to_string()))?;
    Ok(charge)
}

fn path_contours(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path(ctx, 1)?;
        let copy_bytes = {
            let this = cell
                .try_borrow()
                .map_err(|_| HostError::new("Path is in use"))?;
            ContourMeasureIter::copy_bytes(&this.raw_path)
        };
        // Charge before copying the path into `RefCntContourMeasureIter`.
        let charge = host_charge_vm(ctx, copy_bytes)?;
        let iter = {
            let this = cell
                .try_borrow()
                .map_err(|_| HostError::new("Path is in use"))?;
            Rc::new(RefCell::new(ChargedContourIter {
                iter: RefCntContourMeasureIter::new(
                    &this.raw_path,
                    ContourMeasureIter::DEFAULT_TOLERANCE,
                ),
                _charge: charge,
            }))
        };
        let first = next_contour_vm(ctx, &iter)?;
        match first {
            None => ctx.push(vm::Value::Nil)?,
            Some((measure, charge)) => {
                ctx.push_userdata_tagged(
                    ScriptedContourMeasure {
                        measure,
                        iter,
                        _charge: charge,
                    },
                    CONTOUR_MEASURE_USERDATA_TAG,
                )?;
            }
        }
        Ok(1)
    })
}

fn path_measure(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path(ctx, 1)?;
        let mut charge = HostMemoryCharge::default();
        charge
            .attach_vm(ctx)
            .map_err(|e| HostError::raw(e.to_string()))?;
        let measure = {
            let this = cell
                .try_borrow()
                .map_err(|_| HostError::new("Path is in use"))?;
            PathMeasure::from_path_admitted(
                &this.raw_path,
                ContourMeasureIter::DEFAULT_TOLERANCE,
                |bytes| charge.reserve_to(bytes),
            )
            .map_err(|e| HostError::raw(e.to_string()))?
        };
        charge
            .set(measure.heap_bytes())
            .map_err(|e| HostError::raw(e.to_string()))?;
        ctx.push_userdata_tagged(
            ScriptedPathMeasure {
                measure,
                _charge: charge,
            },
            PATH_MEASURE_USERDATA_TAG,
        )?;
        Ok(1)
    })
}

fn path_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    dispatch_namecall(ctx, "Path", PATH_METHODS)
}

fn path_command_len(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_tagged_userdata::<ScriptedPathCommand>(
        ctx,
        1,
        PATH_COMMAND_USERDATA_TAG,
        "PathCommand",
    )?;
    let len = borrow_tagged(&cell, "PathCommand")?.points.len();
    ctx.push(len as f64)?;
    Ok(1)
}

fn path_command_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let Some(cell) = ctx.to_userdata_tagged::<ScriptedPathCommand>(1, PATH_COMMAND_USERDATA_TAG)
    else {
        return Err(ctx.type_error(1, "PathCommand"));
    };
    let key = ctx.value(2)?;
    let command = cell
        .try_borrow()
        .map_err(|_| HostError::new("PathCommand is in use"))?;
    match key {
        vm::Value::Integer(index) => {
            if let Some(point) = index
                .checked_sub(1)
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| command.points.get(i))
            {
                let (x, y) = (point.x, point.y);
                drop(command);
                ctx.push([x, y, 0.0_f32])?;
            } else {
                drop(command);
                ctx.push(vm::Value::Nil)?;
            }
        }
        vm::Value::Number(index) => {
            if let Some(point) = (index as i64)
                .checked_sub(1)
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| command.points.get(i))
            {
                let (x, y) = (point.x, point.y);
                drop(command);
                ctx.push([x, y, 0.0_f32])?;
            } else {
                drop(command);
                ctx.push(vm::Value::Nil)?;
            }
        }
        vm::Value::String(ref name) => {
            let is_type: std::result::Result<(), HostError> = name.with_bytes(ctx, |bytes| {
                if bytes == b"type" {
                    Ok(())
                } else {
                    Err(HostError::raw(format!(
                        "'{}' is not a valid index of PathCommand",
                        String::from_utf8_lossy(bytes)
                    )))
                }
            })?;
            is_type?;
            let kind = command.command_type;
            drop(command);
            ctx.push(kind)?;
        }
        _ => {
            return Err(HostError::raw(
                "PathCommand index must be a string or number",
            ));
        }
    }
    Ok(1)
}

/// A contour iterator, which holds a copy of the measured path, and its
/// charge; shared by every contour measure it returned.
struct ChargedContourIter {
    iter: RefCntContourMeasureIter,
    _charge: HostMemoryCharge,
}

/// The iterator's next contour and the charge for its tables, made before
/// they are built.
fn next_contour_vm(
    vm: &mut vm::Vm,
    iter: &RefCell<ChargedContourIter>,
) -> std::result::Result<Option<(Rc<ContourMeasure>, HostMemoryCharge)>, HostError> {
    let mut charge = None;
    let next = iter
        .try_borrow_mut()
        .map_err(|_| HostError::new("ContourMeasure iterator is in use"))?
        .iter
        .get()
        .next_admitted(|bytes| {
            // A contour of no length is built and skipped: its tables are gone
            // by now, so its charge goes before the next one's is taken.
            drop(charge.take());
            let mut next_charge = HostMemoryCharge::default();
            next_charge.attach_vm(vm)?;
            next_charge.reserve_to(bytes)?;
            charge = Some(next_charge);
            Ok::<(), Error>(())
        })
        .map_err(|e| HostError::raw(e.to_string()))?;
    Ok(next.map(|measure| (measure, charge.unwrap_or_default())))
}

struct ScriptedContourMeasure {
    measure: Rc<ContourMeasure>,
    iter: Rc<RefCell<ChargedContourIter>>,
    _charge: HostMemoryCharge,
}

impl ScriptedContourMeasure {
    fn measure(&self) -> &ContourMeasure {
        &self.measure
    }
}

fn check_contour_measure(
    ctx: &mut HostCtx<'_>,
    n: usize,
) -> std::result::Result<Rc<RefCell<ScriptedContourMeasure>>, HostError> {
    match ctx.to_userdata_tagged::<ScriptedContourMeasure>(n, CONTOUR_MEASURE_USERDATA_TAG) {
        Some(cell) => Ok(cell),
        None => Err(ctx.type_error(n, "ContourMeasure")),
    }
}

fn contour_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| contour_index_inner(ctx))
}

fn contour_index_inner(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_contour_measure(ctx, 1)?;
    let key = ctx.value(2)?;
    let vm::Value::String(ref s) = key else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    enum Field {
        Length,
        IsClosed,
        Next,
        Other,
    }
    let field = s.with_bytes(ctx, |bytes| match bytes {
        b"length" => Field::Length,
        b"isClosed" => Field::IsClosed,
        b"next" => Field::Next,
        _ => Field::Other,
    })?;
    match field {
        Field::Length => {
            let len = cell
                .try_borrow()
                .map_err(|_| HostError::new("ContourMeasure is in use"))?
                .measure()
                .length();
            ctx.push(f64::from(len))?;
        }
        Field::IsClosed => {
            let closed = cell
                .try_borrow()
                .map_err(|_| HostError::new("ContourMeasure is in use"))?
                .measure()
                .is_closed();
            ctx.push(closed)?;
        }
        Field::Next => {
            let iter = {
                let this = cell
                    .try_borrow()
                    .map_err(|_| HostError::new("ContourMeasure is in use"))?;
                Rc::clone(&this.iter)
            };
            match next_contour_vm(ctx, &iter)? {
                Some((measure, charge)) => {
                    ctx.push_userdata_tagged(
                        ScriptedContourMeasure {
                            measure,
                            iter,
                            _charge: charge,
                        },
                        CONTOUR_MEASURE_USERDATA_TAG,
                    )?;
                }
                None => ctx.push(vm::Value::Nil)?,
            }
        }
        Field::Other => {
            if let Ok(vm::Value::Table(methods)) =
                ctx.named_registry_value(CONTOUR_MEASURE_METHODS_KEY)
            {
                let value: vm::Value = methods.raw_get(ctx, key)?;
                ctx.push(value)?;
            } else {
                ctx.push(vm::Value::Nil)?;
            }
        }
    }
    Ok(1)
}

fn check_f32_arg_vm(ctx: &mut HostCtx<'_>, n: usize) -> std::result::Result<f32, HostError> {
    if n > ctx.top() {
        return Err(ctx.type_error(n, "number"));
    }
    let val = ctx.value(isize::try_from(n).unwrap_or(isize::MAX))?;
    match val {
        vm::Value::Number(v) => Ok(v as f32),
        vm::Value::Integer(v) => Ok(v as f32),
        vm::Value::String(ref s) => s.with_bytes(ctx, |bytes| {
            let text = String::from_utf8_lossy(bytes);
            text.trim()
                .parse::<f64>()
                .map(|v| v as f32)
                .map_err(|_| HostError::raw("error converting Lua string to f32"))
        })?,
        other => Err(HostError::raw(format!(
            "error converting Lua {} to f32",
            other.type_name()
        ))),
    }
}

fn number_arg_vm(
    ctx: &mut HostCtx<'_>,
    n: usize,
    name: &str,
) -> std::result::Result<f32, HostError> {
    if n > ctx.top() {
        return Err(HostError::raw(format!("expected numeric {name}")));
    }
    match ctx.value(isize::try_from(n).unwrap_or(isize::MAX))? {
        vm::Value::Integer(value) => Ok(value as f32),
        vm::Value::Number(value) => Ok(value as f32),
        _ => Err(HostError::raw(format!("expected numeric {name}"))),
    }
}

fn bool_arg_or_vm(
    ctx: &mut HostCtx<'_>,
    n: usize,
    fallback: bool,
) -> std::result::Result<bool, HostError> {
    if n > ctx.top() {
        return Ok(fallback);
    }
    match ctx.value(isize::try_from(n).unwrap_or(isize::MAX))? {
        vm::Value::Boolean(value) => Ok(value),
        _ => Ok(fallback),
    }
}

fn contour_position_and_tangent(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_contour_measure(ctx, 1)?;
        let distance = check_f32_arg_vm(ctx, 2)?;
        let sample = cell
            .try_borrow()
            .map_err(|_| HostError::new("ContourMeasure is in use"))?
            .measure()
            .get_pos_tan(distance);
        ctx.push([sample.pos.x, sample.pos.y, 0.0_f32])?;
        ctx.push([sample.tan.x, sample.tan.y, 0.0_f32])?;
        Ok(2)
    })
}

fn contour_warp(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_contour_measure(ctx, 1)?;
        let point = ctx.check_vector(2)?;
        let result = cell
            .try_borrow()
            .map_err(|_| HostError::new("ContourMeasure is in use"))?
            .measure()
            .warp(Vec2D::new(point[0], point[1]));
        ctx.push([result.x, result.y, 0.0_f32])?;
        Ok(1)
    })
}

fn contour_extract(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_contour_measure(ctx, 1)?;
        let start = number_arg_vm(ctx, 2, "startDistance")?;
        let end = number_arg_vm(ctx, 3, "endDistance")?;
        let start_with_move = bool_arg_or_vm(ctx, 5, true)?;
        let measure = {
            let this = cell
                .try_borrow()
                .map_err(|_| HostError::new("ContourMeasure is in use"))?;
            Rc::clone(&this.measure)
        };
        let room = measure.segment_room(start, end);
        extract_measure_segment_vm(ctx, 4, room, |destination| {
            measure.get_segment(start, end, destination, start_with_move);
        })?;
        Ok(0)
    })
}

fn contour_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    dispatch_namecall(ctx, "ContourMeasure", CONTOUR_METHODS)
}

struct ScriptedPathMeasure {
    measure: PathMeasure,
    _charge: HostMemoryCharge,
}

fn check_path_measure(
    ctx: &mut HostCtx<'_>,
    n: usize,
) -> std::result::Result<Rc<RefCell<ScriptedPathMeasure>>, HostError> {
    check_tagged_userdata::<ScriptedPathMeasure>(ctx, n, PATH_MEASURE_USERDATA_TAG, "PathMeasure")
}

fn path_measure_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_path_measure(ctx, 1)?;
    let key = ctx.value(2)?;
    let Some(bytes) = super::userdata_tags::short_key_bytes(ctx, &key, b"isClosed".len())? else {
        return push_cached_method(ctx, PATH_MEASURE_METHODS_KEY, key);
    };
    match bytes.as_slice() {
        b"length" => {
            let len = borrow_tagged(&cell, "PathMeasure")?.measure.length();
            ctx.push(f64::from(len))?;
            Ok(1)
        }
        b"isClosed" => {
            let closed = borrow_tagged(&cell, "PathMeasure")?.measure.is_closed();
            ctx.push(closed)?;
            Ok(1)
        }
        _ => push_cached_method(ctx, PATH_MEASURE_METHODS_KEY, key),
    }
}

fn path_measure_position_and_tangent(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path_measure(ctx, 1)?;
        let distance = check_f32_arg_vm(ctx, 2)?;
        let sample = borrow_tagged(&cell, "PathMeasure")?.measure.at_distance(distance);
        ctx.push([sample.pos.x, sample.pos.y, 0.0_f32])?;
        ctx.push([sample.tan.x, sample.tan.y, 0.0_f32])?;
        Ok(2)
    })
}

fn path_measure_warp(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path_measure(ctx, 1)?;
        let point = ctx.check_vector(2)?;
        let sample = borrow_tagged(&cell, "PathMeasure")?.measure.at_distance(point[0]);
        ctx.push([
            sample.pos.x - sample.tan.y * point[1],
            sample.pos.y + sample.tan.x * point[1],
            0.0_f32,
        ])?;
        Ok(1)
    })
}

fn path_measure_extract(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path_measure(ctx, 1)?;
        let start = number_arg_vm(ctx, 2, "startDistance")?;
        let end = number_arg_vm(ctx, 3, "endDistance")?;
        let start_with_move = bool_arg_or_vm(ctx, 5, true)?;
        let this = borrow_tagged(&cell, "PathMeasure")?;
        let room = this.measure.segment_room(start, end);
        extract_measure_segment_vm(ctx, 4, room, |destination| {
            this.measure
                .get_segment(start, end, Some(destination), start_with_move);
        })?;
        Ok(0)
    })
}

fn path_measure_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    dispatch_namecall(ctx, "PathMeasure", PATH_MEASURE_METHODS)
}

/// Appends a measured segment to the destination path, charged and
/// reserved before it grows. `room` is the most verbs and points the
/// interval appends (`segment_room`), bounded by the segments the interval
/// covers, not the whole measured path; an empty interval needs none.
fn extract_measure_segment_vm(
    ctx: &mut HostCtx<'_>,
    dest_arg: usize,
    room: (usize, usize),
    append: impl FnOnce(&mut RawPath),
) -> std::result::Result<(), HostError> {
    let destination_cell = ctx
        .to_userdata_tagged::<ScriptedPath>(dest_arg, PATH_USERDATA_TAG)
        .ok_or_else(|| HostError::raw("Path measure extract expects a destination Path"))?;
    let mut destination = borrow_tagged_mut(&destination_cell, "Path")?;
    destination
        .reserve_vm(ctx, room.0, room.1)
        .map_err(|e| HostError::raw(e.to_string()))?;
    append(&mut destination.raw_path);
    destination
        .charge_current_vm(ctx)
        .map_err(|e| HostError::raw(e.to_string()))?;
    destination.mark_dirty();
    Ok(())
}

/// Checked counterpart of lua_topathdata. Path.new() and the PathData passed
/// to update() share ScriptedPath in the approved Rust userdata representation.
#[cfg(test)]
pub(super) fn lua_topathdata(value: &Value) -> Result<Option<RenderRawPath>> {
    let Value::UserData(value) = value else {
        return Ok(None);
    };
    if !value.is::<ScriptedPath>() {
        return Ok(None);
    }
    let path = value.borrow::<ScriptedPath>()?;
    Ok(Some(to_render_raw_path(&path.raw_path)))
}

fn lua_topathdata_vm(vm: &vm::Vm, value: &vm::Value) -> Result<Option<RenderRawPath>> {
    let vm::Value::UserData(ud) = value else {
        return Ok(None);
    };
    let Ok(cell) = ud.cell::<ScriptedPath>(vm) else {
        return Ok(None);
    };
    let path = crate::SafeRefCell::safe_borrow(&cell)?;
    Ok(Some(to_render_raw_path(&path.raw_path)))
}

pub(super) fn call_path_effect_update(
    table: &Table,
    source: RenderRawPath,
    node: ScriptNode,
    owner: Option<super::view_model::ScriptedPropertyListenerOwner>,
) -> Result<Option<RenderRawPath>> {
    let lua = table.lua();
    let function: crate::luau::Function = table.get_field("update")?;
    let node =
        super::lua_artboards::create_scripted_node_userdata(&lua, LuaScriptedNode::new(node))?;
    let raw_table = table.raw()?.clone();
    let raw_fn = function.raw()?.clone();
    let raw_node = node.raw().clone();
    let _property_owner = owner.map(|owner| {
        super::view_model::ScriptViewModelFrameContext::for_lua(&lua).enter_owner(owner)
    });
    let gpu_scope = super::enter_fast_gpu_scope(&lua);
    let result = lua.with_vm(|vm| {
        ensure_path_tags(vm).map_err(Error::from)?;
        let mut path = ScriptedPath::from_render_raw_path(source);
        path.charge_current_vm(vm)?;
        let source_ud = vm
            .create_userdata_tagged(path, PATH_USERDATA_TAG)
            .map_err(Error::from)?;
        let output = raw_fn
            .call_one(
                vm,
                &[
                    vm::Value::Table(raw_table),
                    vm::Value::UserData(source_ud),
                    vm::Value::UserData(raw_node),
                ],
            )
            .map_err(Error::from)?;
        // None is upstream's false result, distinct from a valid empty Path.
        // Rejection itself is not a Lua execution error.
        lua_topathdata_vm(vm, &output)
    });
    super::exit_fast_gpu_scope(&lua, &gpu_scope);
    result
}

pub(super) fn install_vm(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    ensure_path_tags(vm)?;
    super::userdata_tags::install_global_table(vm, "Path", &[("new", path_new)], true, false)
}

#[cfg(test)]
pub(super) fn install_path_global(lua: &Lua) -> Result<()> {
    lua.with_vm(|vm| install_vm(vm).map_err(Error::from))
}

#[cfg(all(test, feature = "compiler"))]
mod upstream_scripted_path_tests {
    use super::*;
    use crate::luau::FromLuaMulti;
    use crate::vm::ScriptVm;

    #[test]
    fn lua_topathdata_accepts_path_and_path_data_and_rejects_the_rest() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let lua = vm.lua();
        let mut source = RenderRawPath::new();
        source.move_to(0.0, 0.0);
        source.line_to(10.0, 0.0);
        // The approved Rust wrapper uses ScriptedPath for both the PathData
        // callback input and script-constructed Path. Exercise both routes.
        let path_data = Value::UserData(
            create_scripted_path(lua, ScriptedPath::from_render_raw_path(source)).unwrap(),
        );
        assert_eq!(
            lua_topathdata(&path_data)
                .unwrap()
                .expect("PathData accepted")
                .verbs()
                .len(),
            2
        );
        let path: Value = vm.eval_bytecode("path_return_type", &compile_source("local p = Path.new(); p:moveTo(Vector(0, 0)); p:lineTo(Vector(10, 0)); return p")).unwrap();
        assert_eq!(
            lua_topathdata(&path)
                .unwrap()
                .expect("Path accepted")
                .verbs()
                .len(),
            2
        );
        assert!(lua_topathdata(&Value::Nil).unwrap().is_none());
        assert!(lua_topathdata(&Value::Number(42.0)).unwrap().is_none());
        assert!(
            lua_topathdata(&Value::Table(lua.create_table()))
                .unwrap()
                .is_none()
        );
        let unrelated = Value::UserData(
            super::super::lua_data_value::create_data_value(
                lua,
                crate::ScriptValue::Number(1.0),
            )
            .unwrap(),
        );
        assert!(matches!(&unrelated, Value::UserData(_)));
        assert!(lua_topathdata(&unrelated).unwrap().is_none());
    }

    // Supplemental seam regression: invalid returns must not take the valid
    // empty-path branch, while actual Lua failures remain callback errors.
    #[test]
    fn path_effect_return_rejection_is_distinct_from_empty_geometry_and_errors() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        for body in ["return nil", "return 42", "return DataValue.number()"] {
            let table: Table = vm
                .eval_bytecode(
                    "rejected_effect",
                    &compile_source(&format!(
                        "return {{update = function(self, path, node) {body} end}}"
                    )),
                )
                .unwrap();
            assert!(
                call_path_effect_update(&table, RenderRawPath::new(), ScriptNode::default(), None,)
                    .unwrap()
                    .is_none()
            );
        }
        let empty: Table = vm
            .eval_bytecode(
                "empty_effect",
                &compile_source(
                    "return {update = function(self, path, node) return Path.new() end}",
                ),
            )
            .unwrap();
        assert!(
            call_path_effect_update(&empty, RenderRawPath::new(), ScriptNode::default(), None,)
                .unwrap()
                .expect("valid empty Path")
                .verbs()
                .is_empty()
        );

        let identity: Table = vm
            .eval_bytecode(
                "identity_effect",
                &compile_source("return {update = function(self, path, node) return path end}"),
            )
            .unwrap();
        let mut source = RenderRawPath::new();
        source.move_to(0.0, 0.0);
        source.line_to(10.0, 0.0);
        assert_eq!(
            call_path_effect_update(&identity, source, ScriptNode::default(), None)
                .unwrap()
                .expect("valid input PathData")
                .verbs()
                .len(),
            2
        );

        let throwing: Table = vm
            .eval_bytecode(
                "throwing_effect",
                &compile_source(
                    "return {update = function(self, path, node) error('path update failed') end}",
                ),
            )
            .unwrap();
        assert!(
            call_path_effect_update(&throwing, RenderRawPath::new(), ScriptNode::default(), None,)
                .unwrap_err()
                .to_string()
                .contains("path update failed")
        );
    }

    fn compile_source(source: &str) -> Vec<u8> {
        crate::luau::compile(source.as_bytes()).expect("compile test Luau source")
    }

    fn eval<R: FromLuaMulti>(source: &str) -> R {
        let vm = ScriptVm::new();
        vm.install_rive_globals().expect("install Rive globals");
        vm.eval_bytecode("upstream_scripted_path", &compile_source(source))
            .expect("evaluate exact upstream script")
    }

    fn assert_approx(actual: f64, expected: f64) {
        assert!((actual - expected).abs() <= f64::EPSILON);
    }

    #[test]
    fn path_contours_returns_first_contour() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             path:close()\n\
             local contour = path:contours()\n\
             return contour ~= nil\n",
        );
        assert!(value);
    }

    #[test]
    fn contour_measure_has_length() {
        let length: f64 = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             path:close()\n\
             local contour = path:contours()\n\
             return contour.length\n",
        );
        assert!(length > 0.0);
        assert!(length < 100.0);
    }

    #[test]
    fn contour_measure_is_closed() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             path:close()\n\
             local contour = path:contours()\n\
             return contour.isClosed\n",
        );
        assert!(value);
    }

    #[test]
    fn contour_measure_is_closed_false_for_open_path() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local contour = path:contours()\n\
             return contour.isClosed\n",
        );
        assert!(!value);
    }

    #[test]
    fn contour_measure_position_and_tangent() {
        let values: (f64, f64, f64, f64) = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             local contour = path:contours()\n\
             local pos, tan = contour:positionAndTangent(0)\n\
             return pos.x, pos.y, tan.x, tan.y\n",
        );
        assert_approx(values.0, 0.0);
        assert_approx(values.1, 0.0);
        assert!(values.2 > 0.0);
        assert_approx(values.3, 0.0);
    }

    #[test]
    fn contour_measure_warp() {
        let values: (f64, f64) = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             local contour = path:contours()\n\
             local result = contour:warp(Vector.xy(5, 2))\n\
             return result.x, result.y\n",
        );
        assert_approx(values.0, 5.0);
        assert_approx(values.1, 2.0);
    }

    fn extracted_path(source: &str) -> AnyUserData {
        eval(source)
    }

    #[test]
    fn contour_measure_extract() {
        let path = extracted_path(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local contour = path:contours()\n\
             local destPath: Path = Path.new()\n\
             contour:extract(0, 10, destPath, true)\n\
             return destPath\n",
        );
        let path = path
            .borrow::<ScriptedPath>()
            .expect("ScriptedPath userdata");
        assert!(!path.raw_path.verbs().is_empty());
    }

    #[test]
    fn contour_measure_extract_defaults_to_start_with_move_true() {
        let path = extracted_path(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local contour = path:contours()\n\
             local destPath: Path = Path.new()\n\
             contour:extract(0, 10, destPath)\n\
             return destPath\n",
        );
        let path = path
            .borrow::<ScriptedPath>()
            .expect("ScriptedPath userdata");
        assert!(!path.raw_path.verbs().is_empty());
        assert_eq!(path.raw_path.verbs()[0], PathVerb::Move);
    }

    #[test]
    fn contour_measure_extract_with_start_with_move_false() {
        let path = extracted_path(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local contour = path:contours()\n\
             local destPath: Path = Path.new()\n\
             destPath:moveTo(Vector.xy(100, 100))\n\
             contour:extract(0, 10, destPath, false)\n\
             return destPath\n",
        );
        let path = path
            .borrow::<ScriptedPath>()
            .expect("ScriptedPath userdata");
        assert!(path.raw_path.verbs().len() > 1);
        assert_eq!(path.raw_path.verbs()[0], PathVerb::Move);
        assert_eq!(path.raw_path.verbs()[1], PathVerb::Line);
    }

    #[test]
    fn contour_measure_next_iterates_contours() {
        let values: (bool, bool) = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:close()\n\
             path:moveTo(Vector.xy(20, 20))\n\
             path:lineTo(Vector.xy(30, 20))\n\
             path:close()\n\
             local contour1 = path:contours()\n\
             local contour2 = contour1.next\n\
             return contour1 ~= nil, contour2 ~= nil\n",
        );
        assert!(values.0);
        assert!(values.1);
    }

    #[test]
    fn contour_measure_next_returns_nil_when_done() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:close()\n\
             local contour1 = path:contours()\n\
             local contour2 = contour1.next\n\
             return contour2 == nil\n",
        );
        assert!(value);
    }

    #[test]
    fn path_measure_returns_path_measure() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             path:close()\n\
             local measure = path:measure()\n\
             return measure ~= nil\n",
        );
        assert!(value);
    }

    #[test]
    fn path_measure_has_length() {
        let length: f64 = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             path:close()\n\
             local measure = path:measure()\n\
             return measure.length\n",
        );
        assert!(length > 0.0);
        assert!(length < 100.0);
    }

    #[test]
    fn path_measure_is_closed_for_single_closed_contour() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             path:close()\n\
             local measure = path:measure()\n\
             return measure.isClosed\n",
        );
        assert!(value);
    }

    #[test]
    fn path_measure_is_closed_false_for_multiple_contours() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:close()\n\
             path:moveTo(Vector.xy(20, 20))\n\
             path:lineTo(Vector.xy(30, 20))\n\
             path:close()\n\
             local measure = path:measure()\n\
             return measure.isClosed\n",
        );
        assert!(!value);
    }

    #[test]
    fn path_measure_is_closed_false_for_open_path() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local measure = path:measure()\n\
             return measure.isClosed\n",
        );
        assert!(!value);
    }

    #[test]
    fn path_measure_position_and_tangent() {
        let values: (f64, f64, f64, f64) = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             local measure = path:measure()\n\
             local pos, tan = measure:positionAndTangent(0)\n\
             return pos.x, pos.y, tan.x, tan.y\n",
        );
        assert_approx(values.0, 0.0);
        assert_approx(values.1, 0.0);
        assert!(values.2 > 0.0);
        assert_approx(values.3, 0.0);
    }

    #[test]
    fn path_measure_warp() {
        let values: (f64, f64) = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             local measure = path:measure()\n\
             local result = measure:warp(Vector.xy(5, 2))\n\
             return result.x, result.y\n",
        );
        assert_approx(values.0, 5.0);
        assert_approx(values.1, 2.0);
    }

    #[test]
    fn path_measure_extract() {
        let path = extracted_path(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local measure = path:measure()\n\
             local destPath: Path = Path.new()\n\
             measure:extract(0, 10, destPath, true)\n\
             return destPath\n",
        );
        let path = path
            .borrow::<ScriptedPath>()
            .expect("ScriptedPath userdata");
        assert!(!path.raw_path.verbs().is_empty());
    }

    #[test]
    fn path_measure_extract_defaults_to_start_with_move_true() {
        let path = extracted_path(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local measure = path:measure()\n\
             local destPath: Path = Path.new()\n\
             measure:extract(0, 10, destPath)\n\
             return destPath\n",
        );
        let path = path
            .borrow::<ScriptedPath>()
            .expect("ScriptedPath userdata");
        assert!(!path.raw_path.verbs().is_empty());
        assert_eq!(path.raw_path.verbs()[0], PathVerb::Move);
    }

    #[test]
    fn path_measure_extract_with_start_with_move_false() {
        let path = extracted_path(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local measure = path:measure()\n\
             local destPath: Path = Path.new()\n\
             destPath:moveTo(Vector.xy(100, 100))\n\
             measure:extract(0, 10, destPath, false)\n\
             return destPath\n",
        );
        let path = path
            .borrow::<ScriptedPath>()
            .expect("ScriptedPath userdata");
        assert!(path.raw_path.verbs().len() > 1);
        assert_eq!(path.raw_path.verbs()[0], PathVerb::Move);
        assert_eq!(path.raw_path.verbs()[1], PathVerb::Line);
    }

    #[test]
    fn path_measure_extract_across_multiple_contours() {
        let path = extracted_path(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:close()\n\
             path:moveTo(Vector.xy(20, 0))\n\
             path:lineTo(Vector.xy(30, 0))\n\
             path:close()\n\
             local measure = path:measure()\n\
             local destPath: Path = Path.new()\n\
             measure:extract(5, 25, destPath, true)\n\
             return destPath\n",
        );
        let path = path
            .borrow::<ScriptedPath>()
            .expect("ScriptedPath userdata");
        assert!(!path.raw_path.verbs().is_empty());
    }
}

/// What paths and their measures are charged against the VM's host memory
/// budget.
#[cfg(all(test, feature = "compiler"))]
mod budget_tests {
    use super::super::host_memory_budget::HostMemoryBudget;
    use super::ScriptedPath;
    use crate::luau::AnyUserData;
    use crate::vm::{ScriptExecutionLimits, ScriptVm};
    use nux_render_api::{PersistentFactory, RecordingFactory};
    use nux_kernels::math::raw_path::RawPath;

    struct Vm {
        vm: ScriptVm,
        _factory: PersistentFactory<RecordingFactory>,
    }

    impl Vm {
        fn with_budget(bytes: usize) -> Self {
            let vm = ScriptVm::new_with_execution_limits(
                ScriptExecutionLimits::new()
                    .with_max_host_memory_bytes(bytes)
                    .with_max_interrupts_per_callback(10_000_000),
            )
            .unwrap();
            let mut factory = PersistentFactory::new(RecordingFactory::new());
            vm.install_render_factory(&mut factory).unwrap();
            vm.install_rive_globals().unwrap();
            Self {
                vm,
                _factory: factory,
            }
        }

        fn used(&self) -> usize {
            HostMemoryBudget::for_lua(self.vm.lua()).unwrap().used()
        }

        fn path_bytes(&self, name: &str) -> usize {
            let path: AnyUserData = self.vm.lua().globals().get(name).unwrap();
            let path = path.borrow::<ScriptedPath>().unwrap();
            let raw = &path.raw_path;
            // The capacity exactly, and one render copy of the commands: of
            // what they held, or at most the one extra verb and point a
            // command reserves for a move it may not have needed.
            let exact = raw
                .heap_bytes()
                .saturating_add(RawPath::bytes_for(raw.verbs().len(), raw.points().len()));
            let charged = path.charge.bytes();
            assert!(
                (exact..=exact + RawPath::bytes_for(1, 1)).contains(&charged),
                "charged {charged}, holds {exact}"
            );
            charged
        }

        fn refused(&self, script: &str) -> String {
            let (failed, error): (bool, String) = self.vm.eval(script).unwrap();
            assert!(failed, "expected a refusal, got success");
            assert!(error.contains("host memory budget"), "{error}");
            error
        }
    }

    /// A source of 200 cubic curves: its measure has about 50 segments per
    /// curve.
    const WAVY: &str = "source = Path.new() \
         source:moveTo(Vector.xy(0, 0)) \
         for i = 1, 200 do \
           source:cubicTo(Vector.xy(i * 10 - 7, 300), Vector.xy(i * 10 - 3, -300), Vector.xy(i * 10, 0)) \
         end ";

    #[test]
    fn a_path_is_charged_its_capacity_and_one_render_copy() {
        let vm = Vm::with_budget(64 * 1024 * 1024);
        vm.vm
            .eval::<()>("p = Path.new() for i = 1, 1000 do p:lineTo(Vector.xy(i, i)) end")
            .unwrap();
        let bytes = vm.path_bytes("p");
        assert_eq!(vm.used(), bytes);
        let estimate = (1001 + 1001 * 8) * 3;
        println!("1,000 lineTo: charged {bytes} bytes (estimate was {estimate})");
    }

    #[test]
    fn a_measure_is_charged_its_tables_and_refunds_when_collected() {
        let vm = Vm::with_budget(64 * 1024 * 1024);
        vm.vm.eval::<()>(WAVY).unwrap();
        let source = vm.used();
        vm.vm.eval::<()>("m = source:measure()").unwrap();
        let measure = vm.used() - source;
        println!("measure of 200 cubics: charged {measure} bytes (was 0)");
        assert!(measure > 50_000, "{measure}");
        vm.vm.eval::<()>("m = nil").unwrap();
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), source);
    }

    #[test]
    fn contours_charge_the_iterator_copy_and_each_contour() {
        let vm = Vm::with_budget(64 * 1024 * 1024);
        vm.vm
            .eval::<()>(&format!(
                "{WAVY} source:moveTo(Vector.xy(0, 500)) source:lineTo(Vector.xy(10, 500))"
            ))
            .unwrap();
        let source = vm.used();
        vm.vm.eval::<()>("c = source:contours()").unwrap();
        let first = vm.used() - source;
        vm.vm.eval::<()>("d = c.next").unwrap();
        let second = vm.used() - source - first;
        println!("contours: iterator and first contour {first} bytes, second {second} (was 0)");
        assert!(first > 50_000, "{first}");
        assert!(second > 0 && second < 1_000, "{second}");
        // Keeping the measures after resetting the source keeps their charge.
        vm.vm.eval::<()>("source:reset()").unwrap();
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), first + second);
        vm.vm.eval::<()>("c = nil d = nil").unwrap();
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), 0);
    }

    // Codex review: a skipped contour of no length kept its charge while the
    // next contour's was taken, so a next that fit was refused.
    #[test]
    fn a_skipped_contour_gives_its_charge_back_before_the_next() {
        const PATH: &str = "source = Path.new() \
             source:moveTo(Vector.xy(0, 0)) source:lineTo(Vector.xy(10, 0)) \
             source:moveTo(Vector.xy(5, 5)) source:lineTo(Vector.xy(5, 5)) \
             source:moveTo(Vector.xy(0, 9)) source:lineTo(Vector.xy(10, 9)) \
             c = source:contours()";
        let probe = Vm::with_budget(64 * 1024 * 1024);
        probe.vm.eval::<()>(PATH).unwrap();
        probe.vm.eval::<()>("d = c.next").unwrap();
        assert!(probe.vm.eval::<bool>("return d ~= nil").unwrap());
        // Exactly room for the source, the iterator and both contours kept.
        let vm = Vm::with_budget(probe.used());
        vm.vm.eval::<()>(PATH).unwrap();
        vm.vm.eval::<()>("d = c.next").unwrap();
        assert!(vm.vm.eval::<bool>("return d ~= nil").unwrap());
    }

    #[test]
    fn a_measure_over_the_budget_is_refused_before_it_is_built() {
        let vm = Vm::with_budget(40_000);
        vm.vm.eval::<()>(WAVY).unwrap();
        vm.refused(
            "local ok, err = pcall(function() return source:measure() end) \
             return not ok, tostring(err)",
        );
        vm.refused(
            "local ok, err = pcall(function() return source:contours() end) \
             return not ok, tostring(err)",
        );
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), vm.path_bytes("source"));
    }

    // Lane E2b admitted an extract on a bound of the whole measured source,
    // so a short extract from a large source could be refused.
    #[test]
    fn an_extract_is_bounded_by_its_interval_not_the_source() {
        let vm = Vm::with_budget(2 * 1024 * 1024);
        vm.vm
            .eval::<()>(
                "source = Path.new() source:moveTo(Vector.xy(0, 0)) \
                 for i = 1, 20000 do source:lineTo(Vector.xy(i, i % 2)) end \
                 m = source:measure() \
                 dest = Path.new()",
            )
            .unwrap();
        vm.vm.eval::<()>("m:extract(0, 3, dest)").unwrap();
        assert_eq!(vm.vm.eval::<usize>("return #dest").unwrap(), 4);
        // The whole source still does not fit.
        vm.refused(
            "local ok, err = pcall(function() \
               for i = 1, 10 do m:extract(0, 1000000, dest) end \
             end) \
             return not ok, tostring(err)",
        );
    }

    #[cfg(panic = "unwind")]
    #[test]
    fn overflowed_contour_measurement_panic_stays_inside_luau_error_boundary() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let (ok_colon, ok_ref, after): (bool, bool, i32) = vm
            .eval(
                r#"
                local p = Path.new()
                p:moveTo(Vector.xy(-1e38, 0))
                p:lineTo(Vector.xy(1e38, 0))
                p:lineTo(Vector.xy(-1e38, 1e38))
                local c = p:contours()
                local ok1 = pcall(function() return c:positionAndTangent(c.length) end)
                local fn_ref = c.positionAndTangent
                local ok2 = pcall(fn_ref, c, c.length)
                return ok1, ok2, 40 + 2
                "#,
            )
            .unwrap();
        assert!(!ok_colon, "colon call panic must be caught by pcall");
        assert!(!ok_ref, "saved method panic must be caught by pcall");
        assert_eq!(after, 42);
    }

    #[test]
    fn non_finite_point_cache_tracks_finite_non_finite_reset_and_add() {
        let vm = Vm::with_budget(64 * 1024 * 1024);
        vm.vm
            .eval::<()>(
                r#"
                p = Path.new()
                p:moveTo(Vector.xy(0, 0))
                p:lineTo(Vector.xy(10, 0))
                p:quadTo(Vector.xy(15, 5), Vector.xy(20, 0))
                p:cubicTo(Vector.xy(22, 4), Vector.xy(28, -4), Vector.xy(30, 0))
                p:close()
                "#,
            )
            .unwrap();
        {
            let p_ud: AnyUserData = vm.vm.lua().globals().get("p").unwrap();
            let p = p_ud.borrow::<ScriptedPath>().unwrap();
            assert_eq!(p.non_finite_point(), None);
        }

        // Appending a NaN invalidates the AllFinite cache.
        vm.vm.eval::<()>("p:lineTo(Vector.xy(0 / 0, 1))").unwrap();
        {
            let p_ud: AnyUserData = vm.vm.lua().globals().get("p").unwrap();
            let p = p_ud.borrow::<ScriptedPath>().unwrap();
            assert_eq!(p.non_finite_point().as_deref(), Some("(NaN, 1)"));
        }

        // Adding a non-finite path into a clean destination invalidates its cache.
        vm.vm
            .eval::<()>(
                r#"
                dest = Path.new()
                dest:moveTo(Vector.xy(1, 2))
                dest:add(p)
                "#,
            )
            .unwrap();
        {
            let dest_ud: AnyUserData = vm.vm.lua().globals().get("dest").unwrap();
            let dest = dest_ud.borrow::<ScriptedPath>().unwrap();
            assert_eq!(dest.non_finite_point().as_deref(), Some("(NaN, 1)"));
        }

        // Resetting restores the AllFinite cache.
        vm.vm.eval::<()>("p:reset()").unwrap();
        {
            let p_ud: AnyUserData = vm.vm.lua().globals().get("p").unwrap();
            let p = p_ud.borrow::<ScriptedPath>().unwrap();
            assert_eq!(p.non_finite_point(), None);
        }
    }

    #[test]
    fn cached_and_pooled_render_paths_keep_budget_charge_and_track_peak_bytes() {
        use crate::NoopScriptHost;
        use crate::contract::ScriptInstance;
        use crate::vm::{ScriptExecutionLimits, ScriptVm};
        use nux_render_api::{PersistentFactory, RecordingFactory};

        // 1. Retained cached/pooled render paths stay charged to HostMemoryBudget
        //    after the Lua Path is collected, and an oversized path rewound to a
        //    small shape keeps its peak-byte size so it is rejected from the 16 KiB pool.
        let vm = ScriptVm::new_with_execution_limits(
            ScriptExecutionLimits::new()
                .with_max_host_memory_bytes(1024 * 1024)
                .with_max_interrupts_per_callback(1_000_000),
        )
        .unwrap();
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let budget = HostMemoryBudget::for_lua(vm.lua()).unwrap();

        let chunk = vm
            .load(
                "budget-path-cache-test",
                r#"
                local paint = Paint.with({ color = 0xff112233 })
                local mode = 0
                local big = nil
                return function(_)
                    return {
                        draw = function(self, renderer)
                            mode += 1
                            if mode <= 2 then
                                -- Draw a small static shape twice so it is admitted to PathCache.
                                local p = Path.new()
                                p:moveTo(Vector.xy(0, 0))
                                p:lineTo(Vector.xy(10, 0))
                                p:lineTo(Vector.xy(10, 10))
                                p:close()
                                renderer:drawPath(p, paint)
                            elseif mode == 3 then
                                -- Draw a large path (> 16 KiB) to establish a high-water peak.
                                big = Path.new()
                                big:moveTo(Vector.xy(0, 0))
                                for i = 1, 2500 do
                                    big:lineTo(Vector.xy(i, i % 5))
                                end
                                renderer:drawPath(big, paint)
                            elseif mode == 4 then
                                -- Rewind `big` in place on the next frame to a tiny 2-verb shape,
                                -- then drop it: peak_bytes (> 16 KiB) must prevent pooling!
                                big:reset()
                                big:moveTo(Vector.xy(0, 0))
                                big:lineTo(Vector.xy(1, 1))
                                renderer:drawPath(big, paint)
                                big = nil
                            end
                        end,
                    }
                end
                "#,
            )
            .unwrap();
        let generator: crate::luau::Function = chunk.call(()).unwrap();
        let tbl: crate::luau::Table = generator.call(crate::luau::Value::Nil).unwrap();
        let mut instance = vm.script_instance_from_table(tbl);
        let mut host = NoopScriptHost;

        for _ in 0..2 {
            vm.advance_render_frame();
            let mut renderer = factory.borrow().make_renderer();
            instance
                .call_draw(&mut factory, &mut renderer, &mut host)
                .unwrap();
            vm.lua().gc_collect().unwrap();
        }
        let retained_small = budget.used();
        let small_geom_bytes = RawPath::bytes_for(4, 3);
        assert!(
            retained_small >= small_geom_bytes * 2,
            "PathCache must charge BOTH the retained backend path AND PathGeometryKey ({retained_small} < {})",
            small_geom_bytes * 2
        );

        // Mode 3: large path (> 16 KiB) drawn.
        vm.advance_render_frame();
        {
            let mut renderer = factory.borrow().make_renderer();
            instance
                .call_draw(&mut factory, &mut renderer, &mut host)
                .unwrap();
        }
        let with_big = budget.used();
        assert!(
            with_big > retained_small + super::MAX_POOLED_PATH_BYTES,
            "large drawn path must charge > 16 KiB (used={with_big}, baseline={retained_small})"
        );

        // Mode 4: rewind large path to tiny shape, draw, drop, GC.
        vm.advance_render_frame();
        {
            let mut renderer = factory.borrow().make_renderer();
            instance
                .call_draw(&mut factory, &mut renderer, &mut host)
                .unwrap();
        }
        vm.lua().gc_collect().unwrap();
        assert_eq!(
            budget.used(),
            retained_small,
            "oversized path rewound to a tiny shape must NOT enter the 16 KiB recycle pool"
        );
        drop(instance);
        drop(generator);
        drop(chunk);
        drop(vm);
        assert_eq!(
            budget.used(),
            0,
            "dropping VM must refund all PathCache charges to 0"
        );

        // 2. Tight-budget same-frame `:reset()` burst evicts/stays bounded within budget.
        let tight = ScriptVm::new_with_execution_limits(
            ScriptExecutionLimits::new()
                .with_max_host_memory_bytes(8 * 1024)
                .with_max_interrupts_per_callback(1_000_000),
        )
        .unwrap();
        let mut tight_factory = PersistentFactory::new(RecordingFactory::new());
        tight.install_render_factory(&mut tight_factory).unwrap();
        tight.install_rive_globals().unwrap();
        let tight_budget = HostMemoryBudget::for_lua(tight.lua()).unwrap();
        let chunk2 = tight
            .load(
                "tight-reset-burst",
                r#"
                local p = Path.new()
                local paint = Paint.with({ color = 0xff445566 })
                return function(_)
                    return {
                        draw = function(self, renderer)
                            for i = 1, 200 do
                                p:reset()
                                p:moveTo(Vector.xy(i, 0))
                                p:lineTo(Vector.xy(i + 10, 0))
                                p:lineTo(Vector.xy(i + 10, 10))
                                p:close()
                                renderer:drawPath(p, paint)
                            end
                        end,
                    }
                end
                "#,
            )
            .unwrap();
        let gen2: crate::luau::Function = chunk2.call(()).unwrap();
        let tbl2: crate::luau::Table = gen2.call(crate::luau::Value::Nil).unwrap();
        let mut inst2 = tight.script_instance_from_table(tbl2);
        tight.advance_render_frame();
        let mut renderer2 = tight_factory.borrow().make_renderer();
        inst2
            .call_draw(&mut tight_factory, &mut renderer2, &mut host)
            .unwrap();
        assert!(
            tight_budget.used() <= 8 * 1024,
            "same-frame reset burst must never exceed HostMemoryBudget (used={})",
            tight_budget.used()
        );

        // 3. Fresh `Path.new()` growth under a tight budget evicts idle pooled
        //    backend paths so drawing & collecting a 400-line path never blocks
        //    constructing a fresh 900-line path in a 20,000-byte budget.
        let tight2 = ScriptVm::new_with_execution_limits(
            ScriptExecutionLimits::new()
                .with_max_host_memory_bytes(20_000)
                .with_max_interrupts_per_callback(1_000_000),
        )
        .unwrap();
        let mut tight2_factory = PersistentFactory::new(RecordingFactory::new());
        tight2.install_render_factory(&mut tight2_factory).unwrap();
        tight2.install_rive_globals().unwrap();
        let chunk3 = tight2
            .load(
                "tight-fresh-path-evict",
                r#"
                local paint = Paint.with({ color = 0xff112233 })
                return function(_)
                    return {
                        draw = function(self, renderer)
                            local p = Path.new()
                            p:moveTo(Vector.xy(0, 0))
                            for i = 1, 400 do
                                p:lineTo(Vector.xy(i, i % 3))
                            end
                            renderer:drawPath(p, paint)
                        end,
                    }
                end
                "#,
            )
            .unwrap();
        let gen3: crate::luau::Function = chunk3.call(()).unwrap();
        let tbl3: crate::luau::Table = gen3.call(crate::luau::Value::Nil).unwrap();
        let mut inst3 = tight2.script_instance_from_table(tbl3);
        tight2.advance_render_frame();
        {
            let mut r3 = tight2_factory.borrow().make_renderer();
            inst3
                .call_draw(&mut tight2_factory, &mut r3, &mut host)
                .unwrap();
        }
        tight2.lua().gc_collect().unwrap();
        tight2
            .eval::<()>(
                r#"
                local fresh = Path.new()
                fresh:moveTo(Vector.xy(0, 0))
                for i = 1, 900 do
                    fresh:lineTo(Vector.xy(i, i % 7))
                end
                assert(#fresh == 901)
                "#,
            )
            .unwrap();

        // 4. Tiny-budget admission filter skip + live-owner geometry-key eviction:
        //    In a 2,500-byte budget, drawing a retained 60-point path across two
        //    frames must NOT allocate an uncharged 16 KiB admission filter and must
        //    leave room for a 150-stop gradient (1,200 B).
        let tiny = ScriptVm::new_with_execution_limits(
            ScriptExecutionLimits::new()
                .with_max_host_memory_bytes(2_500)
                .with_max_interrupts_per_callback(1_000_000),
        )
        .unwrap();
        let mut tiny_factory = PersistentFactory::new(RecordingFactory::new());
        tiny.install_render_factory(&mut tiny_factory).unwrap();
        tiny.install_rive_globals().unwrap();
        let tiny_chunk = tiny
            .load(
                "tiny-retained-path-plus-gradient",
                r#"
                local kept = Path.new()
                kept:moveTo(Vector.xy(0, 0))
                for i = 1, 59 do
                    kept:lineTo(Vector.xy(i, i % 2))
                end
                local paint = Paint.with({ color = 0xff112233 })
                return function(_)
                    return {
                        draw = function(self, renderer)
                            renderer:drawPath(kept, paint)
                        end,
                    }
                end
                "#,
            )
            .unwrap();
        let gen4: crate::luau::Function = tiny_chunk.call(()).unwrap();
        let tbl4: crate::luau::Table = gen4.call(crate::luau::Value::Nil).unwrap();
        let mut inst4 = tiny.script_instance_from_table(tbl4);
        for _ in 0..2 {
            tiny.advance_render_frame();
            let mut r4 = tiny_factory.borrow().make_renderer();
            inst4.call_draw(&mut tiny_factory, &mut r4, &mut host).unwrap();
        }
        tiny.eval::<()>(
            r#"
            local stops = {}
            for i = 1, 150 do
                stops[i] = { position = i / 150, color = 0xff000000 + i }
            end
            local g = Gradient.linear(Vector.xy(0, 0), Vector.xy(10, 0), stops)
            assert(g ~= nil)
            "#,
        )
        .unwrap();
    }

    #[test]
    fn recycled_path_tracks_separate_verb_and_point_peak_bytes() {
        use crate::NoopScriptHost;
        use crate::contract::ScriptInstance;
        use crate::vm::lua_renderer_library::RendererBindings;
        use crate::vm::{ScriptExecutionLimits, ScriptVm};
        use nux_render_api::{
            ColorInt, Factory, FillRule, ImageDecodeError, PersistentFactory,
            RawPath as ApiRawPath, RecordingFactory, RenderBuffer, RenderBufferFlags,
            RenderBufferType, RenderImage, RenderPaint, RenderPath, RenderShader,
        };
        use std::cell::Cell;
        use std::rc::Rc;

        struct CountingFactory {
            inner: RecordingFactory,
            empty_paths_created: Rc<Cell<usize>>,
        }

        impl Factory for CountingFactory {
            fn make_render_buffer(
                &mut self,
                kind: RenderBufferType,
                flags: RenderBufferFlags,
                size: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(kind, flags, size)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner
                    .make_linear_gradient(sx, sy, ex, ey, colors, stops)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                radius: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner
                    .make_radial_gradient(cx, cy, radius, colors, stops)
            }
            fn make_render_path(&mut self, path: ApiRawPath, rule: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, rule)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.empty_paths_created
                    .set(self.empty_paths_created.get().saturating_add(1));
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> std::result::Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
        }

        // Verb-heavy upload: 1,600 (moveTo + close) => 3,200 verbs (3,200 B) + 1,600 points (12,800 B) = 16,000 B <= 16 KiB.
        let verb_heavy_verbs = RawPath::bytes_for(3_200, 0);
        let verb_heavy_points = RawPath::bytes_for(0, 1_600);
        let verb_heavy_total = verb_heavy_verbs + verb_heavy_points;
        assert!(verb_heavy_total <= super::MAX_POOLED_PATH_BYTES);

        // Point-heavy upload: 1 moveTo + 600 cubicTo => 601 verbs (601 B) + 1,801 points (14,408 B) = 15,009 B <= 16 KiB.
        let point_heavy_verbs = RawPath::bytes_for(601, 0);
        let point_heavy_points = RawPath::bytes_for(0, 1_801);
        let point_heavy_total = point_heavy_verbs + point_heavy_points;
        assert!(point_heavy_total <= super::MAX_POOLED_PATH_BYTES);

        // Combined high-water mark across independent verb + point buffers:
        // max(3,200, 601) + max(12,800, 14,408) = 17,608 B > 16 KiB!
        let combined_peak =
            verb_heavy_verbs.max(point_heavy_verbs) + verb_heavy_points.max(point_heavy_points);
        assert!(combined_peak > super::MAX_POOLED_PATH_BYTES);

        let vm = ScriptVm::new_with_execution_limits(
            ScriptExecutionLimits::new()
                .with_max_host_memory_bytes(1024 * 1024)
                .with_max_interrupts_per_callback(1_000_000),
        )
        .unwrap();
        let empty_paths_created = Rc::new(Cell::new(0));
        let mut factory = PersistentFactory::new(CountingFactory {
            inner: RecordingFactory::new(),
            empty_paths_created: Rc::clone(&empty_paths_created),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let budget = HostMemoryBudget::for_lua(vm.lua()).unwrap();
        let bindings = RendererBindings::for_lua(vm.lua()).unwrap();

        let chunk = vm
            .load(
                "alternating-verb-point-peak",
                r#"
                local paint = Paint.with({ color = 0xff112233 })
                local stage = 0
                kept_path = nil
                local function fill_verb_heavy(p)
                    for i = 1, 1600 do
                        p:moveTo(Vector.xy(i, 0))
                        p:close()
                    end
                end
                local function fill_point_heavy(p)
                    p:moveTo(Vector.xy(0, 0))
                    for i = 1, 600 do
                        p:cubicTo(Vector.xy(i, 1), Vector.xy(i, 2), Vector.xy(i + 1, 0))
                    end
                end
                return function(_)
                    return {
                        draw = function(self, renderer)
                            stage += 1
                            if stage == 1 then
                                -- Stage 1: verb-heavy transient path enters recycle pool (16,000 B <= 16 KiB).
                                local p = Path.new()
                                fill_verb_heavy(p)
                                renderer:drawPath(p, paint)
                            elseif stage == 2 then
                                -- Stage 2: point-heavy path recycles the pooled backend path.
                                local p = Path.new()
                                fill_point_heavy(p)
                                renderer:drawPath(p, paint)
                                kept_path = p
                            elseif stage == 3 then
                                -- Stage 3: in-place rewind on a fresh path: point-heavy first...
                                local p = Path.new()
                                fill_point_heavy(p)
                                renderer:drawPath(p, paint)
                                kept_path = p
                            elseif stage == 4 then
                                -- Stage 4: ...then rewind in place to verb-heavy.
                                kept_path:reset()
                                fill_verb_heavy(kept_path)
                                renderer:drawPath(kept_path, paint)
                            end
                        end,
                    }
                end
                "#,
            )
            .unwrap();
        let generator: crate::luau::Function = chunk.call(()).unwrap();
        let tbl: crate::luau::Table = generator.call(crate::luau::Value::Nil).unwrap();
        let mut instance = vm.script_instance_from_table(tbl);
        let mut host = NoopScriptHost;

        // Stage 1: draw verb-heavy transient path, GC -> enters recycle pool.
        vm.advance_render_frame();
        {
            let mut renderer = factory.borrow().inner.make_renderer();
            instance
                .call_draw(&mut factory, &mut renderer, &mut host)
                .unwrap();
        }
        vm.lua().gc_collect().unwrap();
        assert_eq!(empty_paths_created.get(), 1);
        assert_eq!(bindings.path_cache().borrow().pooled_count(), 1);
        assert_eq!(budget.used(), verb_heavy_total);

        // Stage 2: draw point-heavy path -> recycles the pooled RenderPath (no new allocation).
        vm.advance_render_frame();
        {
            let mut renderer = factory.borrow().inner.make_renderer();
            instance
                .call_draw(&mut factory, &mut renderer, &mut host)
                .unwrap();
        }
        assert_eq!(
            empty_paths_created.get(),
            1,
            "stage 2 must recycle the pooled backend path"
        );
        {
            let p_ud: AnyUserData = vm.lua().globals().get("kept_path").unwrap();
            let p = p_ud.borrow::<ScriptedPath>().unwrap();
            let rp = p.render_path.as_ref().expect("drawn render path");
            assert_eq!(
                rp.peak_bytes(),
                combined_peak,
                "recycled path peak_bytes must equal peak_verb_bytes + peak_point_bytes"
            );
            assert_eq!(
                budget.used(),
                p.raw_path.heap_bytes() + combined_peak,
                "HostMemoryBudget must charge the combined verb + point high-water mark"
            );
        }

        // Drop kept_path and GC: combined_peak > 16 KiB must reject pooling!
        vm.eval::<()>("kept_path = nil").unwrap();
        vm.lua().gc_collect().unwrap();
        assert_eq!(
            bindings.path_cache().borrow().pooled_count(),
            0,
            "recycled path whose combined verb + point peak exceeds 16 KiB must be rejected from pool"
        );
        assert_eq!(budget.used(), 0);

        // Stages 3 & 4: test the reverse order (point-heavy -> in-place rewind -> verb-heavy).
        vm.advance_render_frame();
        {
            let mut renderer = factory.borrow().inner.make_renderer();
            instance
                .call_draw(&mut factory, &mut renderer, &mut host)
                .unwrap();
        }
        assert_eq!(empty_paths_created.get(), 2);

        vm.advance_render_frame();
        {
            let mut renderer = factory.borrow().inner.make_renderer();
            instance
                .call_draw(&mut factory, &mut renderer, &mut host)
                .unwrap();
        }
        assert_eq!(
            empty_paths_created.get(),
            2,
            "stage 4 must rewind kept_path's backend path in place"
        );
        {
            let p_ud: AnyUserData = vm.lua().globals().get("kept_path").unwrap();
            let p = p_ud.borrow::<ScriptedPath>().unwrap();
            let rp = p.render_path.as_ref().expect("drawn render path");
            assert_eq!(rp.peak_bytes(), combined_peak);
            assert_eq!(budget.used(), p.raw_path.heap_bytes() + combined_peak);
        }

        vm.eval::<()>("kept_path = nil").unwrap();
        vm.lua().gc_collect().unwrap();
        assert_eq!(bindings.path_cache().borrow().pooled_count(), 0);
        assert_eq!(budget.used(), 0);

        // 5. Tight-budget fallback: when combined verb+point peaks on reuse
        //    would exceed the VM budget (37,000 B: 20,480 B retained RawPath +
        //    17,608 B combined peak = 38,088 B > 37,000 B) while a fresh copy
        //    fits (20,480 + 15,009 = 35,489 B <= 37,000 B), dropping the old
        //    backend path and allocating a fresh one must succeed cleanly!
        let tight = ScriptVm::new_with_execution_limits(
            ScriptExecutionLimits::new()
                .with_max_host_memory_bytes(37_000)
                .with_max_interrupts_per_callback(1_000_000),
        )
        .unwrap();
        let tight_created = Rc::new(Cell::new(0));
        let mut tight_factory = PersistentFactory::new(CountingFactory {
            inner: RecordingFactory::new(),
            empty_paths_created: Rc::clone(&tight_created),
        });
        tight.install_render_factory(&mut tight_factory).unwrap();
        tight.install_rive_globals().unwrap();
        let tight_budget = HostMemoryBudget::for_lua(tight.lua()).unwrap();
        let tight_chunk = tight
            .load(
                "tight-budget-peak-fallback",
                r#"
                local paint = Paint.with({ color = 0xff112233 })
                local p = Path.new()
                kept_tight = p
                local frame = 0
                return function(_)
                    return {
                        draw = function(self, renderer)
                            frame += 1
                            p:reset()
                            if frame == 1 then
                                for i = 1, 1600 do
                                    p:moveTo(Vector.xy(i, 0))
                                    p:close()
                                end
                            else
                                p:moveTo(Vector.xy(0, 0))
                                for i = 1, 600 do
                                    p:cubicTo(Vector.xy(i, 1), Vector.xy(i, 2), Vector.xy(i + 1, 0))
                                end
                            end
                            renderer:drawPath(p, paint)
                        end,
                    }
                end
                "#,
            )
            .unwrap();
        let tight_gen: crate::luau::Function = tight_chunk.call(()).unwrap();
        let tight_tbl: crate::luau::Table = tight_gen.call(crate::luau::Value::Nil).unwrap();
        let mut tight_inst = tight.script_instance_from_table(tight_tbl);

        tight.advance_render_frame();
        {
            let mut r = tight_factory.borrow().inner.make_renderer();
            tight_inst
                .call_draw(&mut tight_factory, &mut r, &mut host)
                .unwrap();
        }
        assert_eq!(tight_created.get(), 1);

        // Frame 2 must fall back from mandatory reuse to a fresh 15,009 B RenderPath.
        tight.advance_render_frame();
        {
            let mut r = tight_factory.borrow().inner.make_renderer();
            tight_inst
                .call_draw(&mut tight_factory, &mut r, &mut host)
                .unwrap();
        }
        assert_eq!(
            tight_created.get(),
            2,
            "tight budget must drop the over-peak old RenderPath and allocate a fresh one"
        );
        {
            let p_ud: AnyUserData = tight.lua().globals().get("kept_tight").unwrap();
            let p = p_ud.borrow::<ScriptedPath>().unwrap();
            let rp = p.render_path.as_ref().expect("fresh fallback render path");
            assert_eq!(rp.peak_bytes(), point_heavy_total);
            assert!(tight_budget.used() <= 37_000);
        }

        // 6. Pool-recycle fallback under tight budget: a pooled verb-heavy path
        //    (16,000 B) cannot stretch to 17,608 B when only 16,500 B remain for
        //    the backend copy, so recycling drops it and allocates a fresh
        //    15,009 B RenderPath.
        let pool_tight = ScriptVm::new_with_execution_limits(
            ScriptExecutionLimits::new()
                .with_max_host_memory_bytes(52_000)
                .with_max_interrupts_per_callback(1_000_000),
        )
        .unwrap();
        let pool_created = Rc::new(Cell::new(0));
        let mut pool_factory = PersistentFactory::new(CountingFactory {
            inner: RecordingFactory::new(),
            empty_paths_created: Rc::clone(&pool_created),
        });
        pool_tight.install_render_factory(&mut pool_factory).unwrap();
        pool_tight.install_rive_globals().unwrap();
        let pool_budget = HostMemoryBudget::for_lua(pool_tight.lua()).unwrap();
        let pool_bindings = RendererBindings::for_lua(pool_tight.lua()).unwrap();
        let pool_chunk = pool_tight
            .load(
                "tight-budget-pool-recycle-fallback",
                r#"
                local paint = Paint.with({ color = 0xff112233 })
                local frame = 0
                local p2 = nil
                return function(_)
                    return {
                        draw = function(self, renderer)
                            frame += 1
                            if frame == 1 then
                                local p1 = Path.new()
                                for i = 1, 1600 do
                                    p1:moveTo(Vector.xy(i, 0))
                                    p1:close()
                                end
                                renderer:drawPath(p1, paint)
                            else
                                renderer:drawPath(p2, paint)
                            end
                        end,
                        prepare_p2 = function(self)
                            p2 = Path.new()
                            p2:moveTo(Vector.xy(0, 0))
                            for i = 1, 600 do
                                p2:cubicTo(Vector.xy(i, 1), Vector.xy(i, 2), Vector.xy(i + 1, 0))
                            end
                        end,
                    }
                end
                "#,
            )
            .unwrap();
        let pool_gen: crate::luau::Function = pool_chunk.call(()).unwrap();
        let pool_tbl: crate::luau::Table = pool_gen.call(crate::luau::Value::Nil).unwrap();
        let prepare_p2: crate::luau::Function = pool_tbl.get("prepare_p2").unwrap();
        let mut pool_inst = pool_tight.script_instance_from_table(pool_tbl.clone());

        pool_tight.advance_render_frame();
        {
            let mut r = pool_factory.borrow().inner.make_renderer();
            pool_inst
                .call_draw(&mut pool_factory, &mut r, &mut host)
                .unwrap();
        }
        pool_tight.lua().gc_collect().unwrap();
        assert_eq!(pool_created.get(), 1);
        assert_eq!(pool_bindings.path_cache().borrow().pooled_count(), 1);

        prepare_p2.call::<()>(pool_tbl).unwrap();
        assert_eq!(
            pool_bindings.path_cache().borrow().pooled_count(),
            1,
            "pooled verb-heavy path must still be present before frame 2 draw"
        );
        // Currently budget.used() == 16,000 (pooled) + raw_cap(p2) + 15,009 (anticipated).
        // On draw, p2 releases its 15,009 anticipated render-copy charge first,
        // leaving `after_transfer = 16,000 + raw_cap(p2)`. Tightening the limit
        // to `after_transfer + 1,000` gives 17,000 B total for the backend path
        // (< 17,608 B combined peak on reuse, >= 15,009 B for a fresh allocation).
        let after_transfer = pool_budget.used() - point_heavy_total;
        HostMemoryBudget::install(pool_tight.lua(), after_transfer + 1_000).unwrap();

        pool_tight.advance_render_frame();
        {
            let mut r = pool_factory.borrow().inner.make_renderer();
            pool_inst
                .call_draw(&mut pool_factory, &mut r, &mut host)
                .unwrap();
        }
        assert_eq!(
            pool_created.get(),
            2,
            "tight budget must drop the over-peak pooled RenderPath and allocate a fresh one"
        );
        assert!(pool_budget.used() <= after_transfer + 1_000);
    }
}
