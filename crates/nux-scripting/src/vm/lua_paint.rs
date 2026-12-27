// Translated from:
// /Users/levi/dev/oss/rive-runtime/src/lua/renderer/lua_paint.cpp
// Installed directly on `nux_luau_vm`'s tagged plain userdata + direct-field
// `GETTABLEKS` getters + `HostCtx` functions (modeled on `lua_mat2d.rs`).
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{AnyUserData, Error, Lua, Result};
#[cfg(test)]
use nux_render_api::Factory as RenderFactory;
use nux_render_api::{
    BlendMode, ColorInt, Mat2D, RenderPaint as RenderPaintTrait, RenderPaintStyle, StrokeCap,
    StrokeJoin,
};
use crate::ScriptPaint as RuntimeScriptPaint;

use super::lua_mat2d::{ScriptedMat2D, ensure_mat2d_tag, push_mat2d};
use super::lua_renderer_library::RendererBindings;
use super::non_finite::{non_finite_matrix, report_non_finite_vm};
use super::renderer::{ScriptedGradient, ensure_gradient_tag, push_gradient};

const PAINT_USERDATA_TAG: u8 = super::userdata_tags::PAINT;
const PAINT_DATA_USERDATA_TAG: u8 = super::userdata_tags::PAINT_DATA;
const PAINT_METHODS_KEY: &str = "nuxie.paint.methods";

/// Maximum resident entries in the per-VM `Paint.with` cache.
const PAINT_CACHE_CAPACITY: usize = 256;
/// Maximum detached prior-frame paints retained for in-place cross-frame reuse
/// when Luau's incremental GC collects transient `Paint.with` handles after
/// eviction.
const PAINT_FREE_POOL_CAPACITY: usize = 128;
/// Maximum LRU tail entries scanned when searching for an unreferenced
/// prior-frame paint to recycle in place.
const PAINT_CACHE_RECYCLE_SCAN: usize = 16;
const NONE_SLOT: u16 = u16::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct PaintCacheKey {
    style: u8,
    color: ColorInt,
    thickness_bits: u32,
    join: u8,
    cap: u8,
    feather_bits: u32,
    blend_mode: u8,
}

impl PaintCacheKey {
    const DEFAULT: Self = Self {
        style: RenderPaintStyle::Fill as u8,
        color: 0xff00_0000,
        thickness_bits: 1.0_f32.to_bits(),
        join: StrokeJoin::Miter as u8,
        cap: StrokeCap::Butt as u8,
        feather_bits: 0.0_f32.to_bits(),
        blend_mode: BlendMode::SrcOver as u8,
    };

    #[inline]
    fn from_fields(
        style: RenderPaintStyle,
        color: ColorInt,
        thickness: f32,
        join: StrokeJoin,
        cap: StrokeCap,
        feather: f32,
        blend_mode: BlendMode,
    ) -> Self {
        Self {
            style: style as u8,
            color,
            thickness_bits: thickness.to_bits(),
            join: join as u8,
            cap: cap as u8,
            feather_bits: feather.to_bits(),
            blend_mode: blend_mode as u8,
        }
    }

    #[inline]
    fn same_non_color(&self, other: &Self) -> bool {
        self.style == other.style
            && self.thickness_bits == other.thickness_bits
            && self.join == other.join
            && self.cap == other.cap
            && self.feather_bits == other.feather_bits
            && self.blend_mode == other.blend_mode
    }
}

pub(super) struct SharedRenderPaint {
    pub(super) paint: RefCell<Box<dyn RenderPaintTrait>>,
    /// Most recent confirmed `render_frame_id` in which this backend paint was
    /// created, updated, or passed to `renderer:drawPath` (`None` if used while
    /// the submission frame ID was uncertain). Recycling in place is only
    /// permitted when `Rc::strong_count == 1` and both `last_used_frame_id` and
    /// `current_frame` are confirmed distinct `Some(prev) != Some(curr)`.
    last_used_frame_id: Cell<Option<u64>>,
}

impl SharedRenderPaint {
    fn new(paint: Box<dyn RenderPaintTrait>, frame_id: Option<u64>) -> Self {
        Self {
            paint: RefCell::new(paint),
            last_used_frame_id: Cell::new(frame_id),
        }
    }

    #[inline]
    pub(super) fn mark_used(&self, frame_id: Option<u64>) {
        self.last_used_frame_id.set(frame_id);
    }

    #[inline]
    fn can_recycle_in_frame(&self, current_frame: Option<u64>) -> bool {
        matches!(
            (self.last_used_frame_id.get(), current_frame),
            (Some(prev), Some(curr)) if prev != curr
        )
    }
}

struct PaintCacheSlot {
    key: PaintCacheKey,
    paint: Rc<SharedRenderPaint>,
    prev: u16,
    next: u16,
}

/// Bounded per-VM Copy-on-Write cache + cross-frame recycle pool for
/// gradient-less `Paint.with(...)` handles.
///
/// Repeated `Paint.with(...)` definitions hit in O(1) with zero factory or
/// deferred wire ops. Unique animating-color definitions recycle unreferenced
/// prior-frame backend paints in place, emitting only the changed setter op
/// (e.g. a single `PaintColor`) instead of `MakePaint` + full setters + GC
/// `DestroyResource`.
pub(super) struct PaintCache {
    factory_epoch: u64,
    index: HashMap<PaintCacheKey, u16>,
    slots: Vec<Option<PaintCacheSlot>>,
    free_slots: Vec<u16>,
    free_pool: Vec<(PaintCacheKey, Rc<SharedRenderPaint>)>,
    head: u16,
    tail: u16,
}

impl Default for PaintCache {
    fn default() -> Self {
        Self {
            factory_epoch: 0,
            index: HashMap::new(),
            slots: Vec::new(),
            free_slots: Vec::new(),
            free_pool: Vec::new(),
            head: NONE_SLOT,
            tail: NONE_SLOT,
        }
    }
}

impl PaintCache {
    pub(super) fn clear(&mut self) {
        self.factory_epoch = 0;
        self.index.clear();
        self.slots.clear();
        self.free_slots.clear();
        self.free_pool.clear();
        self.head = NONE_SLOT;
        self.tail = NONE_SLOT;
    }

    fn drain_for_factory(&mut self, factory_epoch: u64) -> Vec<Rc<SharedRenderPaint>> {
        if self.factory_epoch == factory_epoch {
            return Vec::new();
        }
        self.factory_epoch = factory_epoch;
        self.index.clear();
        self.free_slots.clear();
        self.head = NONE_SLOT;
        self.tail = NONE_SLOT;
        let mut stale = Vec::with_capacity(self.slots.len().saturating_add(self.free_pool.len()));
        for slot in self.slots.drain(..).flatten() {
            stale.push(slot.paint);
        }
        for (_, paint) in self.free_pool.drain(..) {
            stale.push(paint);
        }
        stale
    }

    fn unlink(&mut self, idx: u16) {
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

    fn push_front(&mut self, idx: u16) {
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
        self.unlink(idx);
        self.push_front(idx);
    }

    fn remove_slot(&mut self, idx: u16) -> Option<(PaintCacheKey, Rc<SharedRenderPaint>)> {
        self.unlink(idx);
        let slot = self.slots.get_mut(usize::from(idx))?.take()?;
        self.index.remove(&slot.key);
        self.free_slots.push(idx);
        Some((slot.key, slot.paint))
    }

    fn lookup_or_take_recyclable(
        &mut self,
        factory_epoch: u64,
        key: PaintCacheKey,
        current_frame: Option<u64>,
    ) -> (PaintCacheLookup, Vec<Rc<SharedRenderPaint>>) {
        let stale = self.drain_for_factory(factory_epoch);
        if let Some(&idx) = self.index.get(&key) {
            self.move_to_front(idx);
            if let Some(Some(slot)) = self.slots.get(usize::from(idx)) {
                slot.paint.mark_used(current_frame);
                return (PaintCacheLookup::Hit(Rc::clone(&slot.paint)), stale);
            }
        }

        // Prefer an exact-key match or recycling a detached prior-frame paint
        // returned by Lua GC so animating colors do not emit MakePaint /
        // DestroyResource even when GC sweeps several frames after eviction.
        let mut fallback_free: Option<usize> = None;
        let mut same_non_color_free: Option<usize> = None;
        for (i, (old_key, paint)) in self.free_pool.iter().enumerate() {
            if *old_key == key {
                let (old_key, paint) = self.free_pool.swap_remove(i);
                return (PaintCacheLookup::Recycled(old_key, paint), stale);
            }
            if Rc::strong_count(paint) != 1 || !paint.can_recycle_in_frame(current_frame) {
                continue;
            }
            if same_non_color_free.is_none() && old_key.same_non_color(&key) {
                same_non_color_free = Some(i);
            } else if fallback_free.is_none() {
                fallback_free = Some(i);
            }
        }
        if let Some(i) = same_non_color_free.or(fallback_free) {
            let (old_key, paint) = self.free_pool.swap_remove(i);
            return (PaintCacheLookup::Recycled(old_key, paint), stale);
        }

        // Once the cache is at capacity, scan up to PAINT_CACHE_RECYCLE_SCAN
        // oldest LRU entries for an unreferenced prior-frame paint to recycle
        // in place.
        if self.index.len() >= PAINT_CACHE_CAPACITY {
            let mut cur = self.tail;
            let mut fallback_slot: Option<u16> = None;
            for _ in 0..PAINT_CACHE_RECYCLE_SCAN {
                if cur == NONE_SLOT {
                    break;
                }
                let (prev, recyclable, same_non_color) = match self.slots.get(usize::from(cur)) {
                    Some(Some(slot)) => {
                        let recyclable = Rc::strong_count(&slot.paint) == 1
                            && slot.paint.can_recycle_in_frame(current_frame);
                        (slot.prev, recyclable, slot.key.same_non_color(&key))
                    }
                    _ => break,
                };
                if recyclable {
                    if same_non_color {
                        if let Some((old_key, paint)) = self.remove_slot(cur) {
                            return (PaintCacheLookup::Recycled(old_key, paint), stale);
                        }
                    } else if fallback_slot.is_none() {
                        fallback_slot = Some(cur);
                    }
                }
                cur = prev;
            }
            if let Some(idx) = fallback_slot
                && let Some((old_key, paint)) = self.remove_slot(idx)
            {
                return (PaintCacheLookup::Recycled(old_key, paint), stale);
            }
        }

        (PaintCacheLookup::Miss, stale)
    }

    fn insert(
        &mut self,
        factory_epoch: u64,
        key: PaintCacheKey,
        paint: Rc<SharedRenderPaint>,
    ) -> Vec<Rc<SharedRenderPaint>> {
        let mut to_drop = self.drain_for_factory(factory_epoch);
        if let Some(&existing_idx) = self.index.get(&key) {
            if let Some(Some(slot)) = self.slots.get_mut(usize::from(existing_idx)) {
                let prev = std::mem::replace(&mut slot.paint, paint);
                to_drop.push(prev);
            }
            self.move_to_front(existing_idx);
            return to_drop;
        }
        let idx = if let Some(idx) = self.free_slots.pop() {
            idx
        } else if self.slots.len() < PAINT_CACHE_CAPACITY
            && let Ok(next_idx) = u16::try_from(self.slots.len())
        {
            self.slots.push(None);
            next_idx
        } else {
            let tail = self.tail;
            if let Some((_, evicted)) = self.remove_slot(tail) {
                to_drop.push(evicted);
            }
            match self.free_slots.pop() {
                Some(idx) => idx,
                None => {
                    to_drop.push(paint);
                    return to_drop;
                }
            }
        };
        if let Some(slot_ref) = self.slots.get_mut(usize::from(idx)) {
            *slot_ref = Some(PaintCacheSlot {
                key,
                paint,
                prev: NONE_SLOT,
                next: NONE_SLOT,
            });
            self.index.insert(key, idx);
            self.push_front(idx);
        }
        to_drop
    }

    fn return_dropped_paint(
        &mut self,
        factory_epoch: u64,
        key: PaintCacheKey,
        paint: Rc<SharedRenderPaint>,
    ) {
        if self.factory_epoch == factory_epoch
            && factory_epoch != 0
            && self.free_pool.len() < PAINT_FREE_POOL_CAPACITY
        {
            self.free_pool.push((key, paint));
        }
    }
}

enum PaintCacheLookup {
    Hit(Rc<SharedRenderPaint>),
    Recycled(PaintCacheKey, Rc<SharedRenderPaint>),
    Miss,
}

#[inline]
fn decode_style(value: u8) -> RenderPaintStyle {
    match value {
        0 => RenderPaintStyle::Stroke,
        _ => RenderPaintStyle::Fill,
    }
}

#[inline]
fn decode_join(value: u8) -> StrokeJoin {
    match value {
        1 => StrokeJoin::Round,
        2 => StrokeJoin::Bevel,
        _ => StrokeJoin::Miter,
    }
}

#[inline]
fn decode_cap(value: u8) -> StrokeCap {
    match value {
        1 => StrokeCap::Round,
        2 => StrokeCap::Square,
        _ => StrokeCap::Butt,
    }
}

#[inline]
fn decode_blend_mode(value: u8) -> BlendMode {
    match value {
        12 => BlendMode::Additive,
        14 => BlendMode::Screen,
        15 => BlendMode::Overlay,
        16 => BlendMode::Darken,
        17 => BlendMode::Lighten,
        18 => BlendMode::ColorDodge,
        19 => BlendMode::ColorBurn,
        20 => BlendMode::HardLight,
        21 => BlendMode::SoftLight,
        22 => BlendMode::Difference,
        23 => BlendMode::Exclusion,
        24 => BlendMode::Multiply,
        25 => BlendMode::Hue,
        26 => BlendMode::Saturation,
        27 => BlendMode::Color,
        28 => BlendMode::Luminosity,
        _ => BlendMode::SrcOver,
    }
}

/// Apply ONLY the non-color properties that differ between `from` and `to`.
fn apply_paint_non_color_diff(
    paint: &mut dyn RenderPaintTrait,
    from: PaintCacheKey,
    to: PaintCacheKey,
) {
    if from.style != to.style {
        paint.style(decode_style(to.style));
    }
    if from.thickness_bits != to.thickness_bits {
        paint.thickness(f32::from_bits(to.thickness_bits));
    }
    if from.join != to.join {
        paint.join(decode_join(to.join));
    }
    if from.cap != to.cap {
        paint.cap(decode_cap(to.cap));
    }
    if from.feather_bits != to.feather_bits {
        paint.feather(f32::from_bits(to.feather_bits));
    }
    if from.blend_mode != to.blend_mode {
        let mode = decode_blend_mode(to.blend_mode);
        paint.blend_mode(mode);
        paint.additiveness(nux_kernels::blend_mode::additiveness_for(mode, 255));
    }
}

/// Apply ONLY the properties that differ between `from` and `to` onto `paint`.
/// Used both to initialize a fresh `RenderPaint` (with `from = PaintCacheKey::DEFAULT`)
/// without emitting redundant default-value ops and to recycle a prior-frame
/// cached paint in place with minimal diff commands.
fn apply_paint_key_diff(
    paint: &mut dyn RenderPaintTrait,
    from: PaintCacheKey,
    to: PaintCacheKey,
) {
    apply_paint_non_color_diff(paint, from, to);
    if from.color != to.color {
        paint.color(to.color);
    }
}

struct PaintTagInstalled;
struct PaintDataTagInstalled;

fn ensure_paint_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<PaintTagInstalled>().is_some() {
        return Ok(());
    }
    ensure_mat2d_tag(vm)?;
    ensure_gradient_tag(vm)?;

    let methods = vm.create_table()?;
    let copy_fn = vm.create_fn("copy", paint_copy)?;
    methods.set(vm, "copy", copy_fn)?;
    methods.set_readonly(vm, true)?;
    vm.set_named_registry_value(PAINT_METHODS_KEY, &methods)?;

    let metatable = vm.create_table()?;
    vm.register_fns(
        &metatable,
        &[
            ("__index", paint_index),
            ("__newindex", paint_newindex),
            ("__namecall", paint_namecall),
        ],
    )?;
    metatable.set_readonly(vm, true)?;
    super::userdata_tags::install_builtin_tag_metatable(vm, PAINT_USERDATA_TAG, &metatable)?;
    vm.register_direct_fields::<ScriptedPaint>(
        PAINT_USERDATA_TAG,
        &[
            ("thickness", |p| f64::from(p.thickness)),
            ("feather", |p| f64::from(p.feather)),
            ("color", |p| f64::from(p.color)),
        ],
    )?;
    vm.set_app_data(PaintTagInstalled);
    Ok(())
}

fn ensure_paint_data_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<PaintDataTagInstalled>().is_some() {
        return Ok(());
    }
    ensure_mat2d_tag(vm)?;

    let metatable = vm.create_table()?;
    let index_fn = vm.create_fn("__index", paint_data_index)?;
    metatable.set(vm, "__index", index_fn)?;
    metatable.set_readonly(vm, true)?;
    super::userdata_tags::install_builtin_tag_metatable(vm, PAINT_DATA_USERDATA_TAG, &metatable)?;
    vm.register_direct_fields::<ScriptedPaintData>(
        PAINT_DATA_USERDATA_TAG,
        &[
            ("thickness", |p| f64::from(p.0.thickness)),
            ("feather", |p| f64::from(p.0.feather)),
            ("color", |p| f64::from(p.0.color)),
        ],
    )?;
    vm.set_app_data(PaintDataTagInstalled);
    Ok(())
}

#[allow(dead_code)]
pub(super) fn create_scripted_paint_data(
    lua: &Lua,
    paint: RuntimeScriptPaint,
) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_paint_data_tag(vm).map_err(Error::from))?;
    lua.create_tagged_userdata(ScriptedPaintData(paint), PAINT_DATA_USERDATA_TAG)
}

pub(super) fn create_scripted_paint_data_vm(
    vm: &mut vm::Vm,
    paint: RuntimeScriptPaint,
) -> std::result::Result<vm::AnyUserData, HostError> {
    ensure_paint_data_tag(vm)?;
    super::userdata_tags::create_tagged_userdata_vm(
        vm,
        ScriptedPaintData(paint),
        PAINT_DATA_USERDATA_TAG,
    )
}

impl RendererBindings {
    pub(super) fn install_paint_vm(&self, vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
        ensure_paint_tag(vm)?;
        vm.set_app_data(self.clone());
        super::userdata_tags::install_global_table(
            vm,
            "Paint",
            &[("new", paint_new), ("with", paint_with)],
            true,
            false,
        )
    }
}

pub(super) struct ScriptedPaintData(pub(super) RuntimeScriptPaint);

#[derive(Clone, Copy)]
enum PaintField {
    Style,
    Join,
    Cap,
    Thickness,
    BlendMode,
    Feather,
    Color,
    Gradient,
    GradientTransform,
    Copy,
}

fn match_paint_field(bytes: &[u8]) -> Option<PaintField> {
    match bytes {
        b"style" => Some(PaintField::Style),
        b"join" => Some(PaintField::Join),
        b"cap" => Some(PaintField::Cap),
        b"thickness" => Some(PaintField::Thickness),
        b"blendMode" => Some(PaintField::BlendMode),
        b"feather" => Some(PaintField::Feather),
        b"color" => Some(PaintField::Color),
        b"gradient" => Some(PaintField::Gradient),
        b"gradientTransform" => Some(PaintField::GradientTransform),
        b"copy" => Some(PaintField::Copy),
        _ => None,
    }
}

#[cold]
#[inline(never)]
fn paint_in_use_err() -> HostError {
    HostError::new("Paint is in use")
}

#[cold]
#[inline(never)]
fn paint_data_in_use_err() -> HostError {
    HostError::new("PaintData is in use")
}

#[derive(Clone, Copy)]
enum PaintUpdate {
    Style(RenderPaintStyle),
    Join(StrokeJoin),
    Cap(StrokeCap),
    Thickness(f32),
    BlendMode(BlendMode),
    Feather(f32),
    Color(ColorInt),
    GradientTransform(Mat2D),
}

#[inline(never)]
fn apply_cached_paint_update(this: &mut ScriptedPaint, update: PaintUpdate) {
    match update {
        PaintUpdate::Style(style) => this.style = style,
        PaintUpdate::Join(join) => this.join = join,
        PaintUpdate::Cap(cap) => this.cap = cap,
        PaintUpdate::Thickness(thickness) => this.thickness = thickness,
        PaintUpdate::BlendMode(blend_mode) => this.blend_mode = blend_mode,
        PaintUpdate::Feather(feather) => this.feather = feather,
        PaintUpdate::Color(color) => this.color = color,
        PaintUpdate::GradientTransform(transform) => this.gradient_transform = transform,
    }
}

#[inline(never)]
fn apply_backend_paint_update(paint: &mut dyn RenderPaintTrait, update: PaintUpdate) {
    match update {
        PaintUpdate::Style(style) => paint.style(style),
        PaintUpdate::Join(join) => paint.join(join),
        PaintUpdate::Cap(cap) => paint.cap(cap),
        PaintUpdate::Thickness(thickness) => paint.thickness(thickness),
        PaintUpdate::BlendMode(blend_mode) => {
            paint.blend_mode(blend_mode);
            paint.additiveness(
                nux_kernels::blend_mode::additiveness_for(blend_mode, 255),
            );
        }
        PaintUpdate::Feather(feather) => paint.feather(feather),
        PaintUpdate::Color(color) => paint.color(color),
        PaintUpdate::GradientTransform(transform) => paint.shader_transform(transform),
    }
}

#[inline(never)]
fn apply_paint_update_direct(
    ctx: &mut HostCtx<'_>,
    this: &mut ScriptedPaint,
    update: PaintUpdate,
) -> std::result::Result<(), HostError> {
    let render_paint = Rc::clone(&this.render_paint);
    let mut paint = render_paint
        .paint
        .try_borrow_mut()
        .map_err(|_| paint_in_use_err())?;
    apply_cached_paint_update(this, update);
    crate::luau::with_lent_vm_result(ctx, || {
        apply_backend_paint_update(&mut **paint, update);
        Ok(())
    })
}

#[inline(never)]
fn apply_paint_gradient(
    ctx: &mut HostCtx<'_>,
    render_paint: &Rc<SharedRenderPaint>,
    gradient_slot: &GradientSlot,
    gradient: Option<ScriptedGradient>,
) -> std::result::Result<(), HostError> {
    let mut paint = render_paint
        .paint
        .try_borrow_mut()
        .map_err(|_| paint_in_use_err())?;
    let prev_gradient = {
        let mut slot = gradient_slot
            .try_borrow_mut()
            .map_err(|_| HostError::new("Gradient is in use"))?;
        std::mem::replace(&mut *slot, gradient.clone())
    };
    crate::luau::with_lent_vm_result(ctx, || {
        paint.shader(gradient.as_ref().map(|g| &*g.shader));
        drop(prev_gradient);
        drop(gradient);
        Ok(())
    })
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn push_paint_common_field(
    ctx: &mut HostCtx<'_>,
    field: PaintField,
    style: RenderPaintStyle,
    join: StrokeJoin,
    cap: StrokeCap,
    thickness: f32,
    blend_mode: BlendMode,
    feather: f32,
    color: ColorInt,
) -> std::result::Result<usize, HostError> {
    match field {
        PaintField::Style => ctx.push(style_name(style))?,
        PaintField::Join => ctx.push(join_name(join))?,
        PaintField::Cap => ctx.push(cap_name(cap))?,
        PaintField::Thickness => ctx.push(f64::from(thickness))?,
        PaintField::BlendMode => ctx.push(blend_mode_name(blend_mode))?,
        PaintField::Feather => ctx.push(f64::from(feather))?,
        PaintField::Color => ctx.push(f64::from(color))?,
        PaintField::Gradient | PaintField::GradientTransform | PaintField::Copy => {
            ctx.push(vm::Value::Nil)?;
        }
    }
    Ok(1)
}

fn paint_data_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let Some(cell) = ctx.to_userdata_tagged::<ScriptedPaintData>(1, PAINT_DATA_USERDATA_TAG) else {
        return Err(ctx.type_error(1, "PaintData"));
    };
    let key = ctx.value(2)?;
    let vm::Value::String(s) = key else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    let Some(field) = s.with_bytes(ctx, match_paint_field)? else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    if matches!(field, PaintField::GradientTransform) {
        push_mat2d(ctx, Mat2D::IDENTITY)?;
        return Ok(1);
    }
    let (style, join, cap, thickness, blend_mode, feather, color) = {
        let data = cell.try_borrow().map_err(|_| paint_data_in_use_err())?;
        let p = &data.0;
        (
            p.style,
            p.join,
            p.cap,
            p.thickness,
            p.blend_mode(),
            p.feather,
            p.color,
        )
    };
    push_paint_common_field(
        ctx, field, style, join, cap, thickness, blend_mode, feather, color,
    )
}

/// The gradient a paint draws with, shared with what keeps the paint's
/// render paint (a Text it styles), so the gradient's charge stays for as
/// long as anything draws with its shader.
pub(super) type GradientSlot = Rc<RefCell<Option<ScriptedGradient>>>;

pub(super) struct ScriptedPaint {
    context: RendererBindings,
    pub(super) render_paint: Rc<SharedRenderPaint>,
    /// True while `render_paint` originated from the per-VM `Paint.with` cache.
    /// Mutating this handle detaches into a private `RenderPaint` (Copy-on-Write)
    /// when shared, and dropping an evicted last owner returns the backend paint
    /// to the VM's bounded recycle pool.
    shared_cached: bool,
    factory_epoch: u64,
    writing: Cell<bool>,
    style: RenderPaintStyle,
    color: ColorInt,
    thickness: f32,
    join: StrokeJoin,
    cap: StrokeCap,
    feather: f32,
    blend_mode: BlendMode,
    gradient: GradientSlot,
    gradient_transform: Mat2D,
}

impl Drop for ScriptedPaint {
    fn drop(&mut self) {
        if !self.shared_cached || self.factory_epoch == 0 {
            return;
        }
        // Only return to the recycle pool if this handle is the sole remaining
        // owner (evicted from the cache map) and the factory epoch still matches.
        if Rc::strong_count(&self.render_paint) == 1
            && let Ok(mut cache) = self.context.paint_cache().try_borrow_mut()
        {
            let key = PaintCacheKey::from_fields(
                self.style,
                self.color,
                self.thickness,
                self.join,
                self.cap,
                self.feather,
                self.blend_mode,
            );
            cache.return_dropped_paint(self.factory_epoch, key, Rc::clone(&self.render_paint));
        }
    }
}

struct PaintWriteGuard(Rc<RefCell<ScriptedPaint>>);

impl Drop for PaintWriteGuard {
    fn drop(&mut self) {
        if let Ok(this) = self.0.try_borrow() {
            this.writing.set(false);
        }
    }
}

fn enter_paint_write_guard(
    cell: &Rc<RefCell<ScriptedPaint>>,
) -> std::result::Result<PaintWriteGuard, HostError> {
    let this = cell.try_borrow().map_err(|_| paint_in_use_err())?;
    if this.writing.replace(true) {
        return Err(paint_in_use_err());
    }
    Ok(PaintWriteGuard(Rc::clone(cell)))
}

struct ParsedPaintDefinition {
    style: RenderPaintStyle,
    color: ColorInt,
    thickness: f32,
    join: StrokeJoin,
    cap: StrokeCap,
    feather: f32,
    blend_mode: BlendMode,
    gradient: Option<ScriptedGradient>,
    gradient_transform: Mat2D,
    /// True whenever the definition table explicitly contained a `gradient` key
    /// (even with a non-Gradient value like `false`, which invokes `shader(None)`).
    saw_gradient_field: bool,
    /// True when a `color` field appeared after an explicit `gradient` field
    /// during raw table iteration so `Paint.with` preserves the original setter
    /// order where `color(...)` overrides `shader(...)` and vice versa.
    color_after_gradient: bool,
}

impl Default for ParsedPaintDefinition {
    fn default() -> Self {
        Self {
            style: RenderPaintStyle::Fill,
            color: 0xff00_0000,
            thickness: 1.0,
            join: StrokeJoin::Miter,
            cap: StrokeCap::Butt,
            feather: 0.0,
            blend_mode: BlendMode::SrcOver,
            gradient: None,
            gradient_transform: Mat2D::IDENTITY,
            saw_gradient_field: false,
            color_after_gradient: false,
        }
    }
}

impl ParsedPaintDefinition {
    #[inline]
    fn cache_key(&self) -> PaintCacheKey {
        PaintCacheKey::from_fields(
            self.style,
            self.color,
            self.thickness,
            self.join,
            self.cap,
            self.feather,
            self.blend_mode,
        )
    }

    #[inline]
    fn is_cacheable(&self) -> bool {
        !self.saw_gradient_field
            && self.gradient.is_none()
            && self.gradient_transform == Mat2D::IDENTITY
    }

    fn apply_parsed_field(&mut self, parsed: ParsedPaintField) {
        match parsed {
            ParsedPaintField::Update(PaintUpdate::Style(v)) => self.style = v,
            ParsedPaintField::Update(PaintUpdate::Join(v)) => self.join = v,
            ParsedPaintField::Update(PaintUpdate::Cap(v)) => self.cap = v,
            ParsedPaintField::Update(PaintUpdate::Thickness(v)) => self.thickness = v,
            ParsedPaintField::Update(PaintUpdate::BlendMode(v)) => self.blend_mode = v,
            ParsedPaintField::Update(PaintUpdate::Feather(v)) => self.feather = v,
            ParsedPaintField::Update(PaintUpdate::Color(v)) => {
                self.color = v;
                if self.saw_gradient_field {
                    self.color_after_gradient = true;
                }
            }
            ParsedPaintField::Update(PaintUpdate::GradientTransform(v)) => {
                self.gradient_transform = v;
            }
            ParsedPaintField::Gradient(g) => {
                self.gradient = g;
                self.saw_gradient_field = true;
                self.color_after_gradient = false;
            }
        }
    }
}

#[inline(never)]
fn parse_paint_definition_vm(
    ctx: &mut HostCtx<'_>,
    definition: &vm::Table,
) -> std::result::Result<ParsedPaintDefinition, HostError> {
    let pairs = definition.pairs::<vm::Value, vm::Value>(ctx)?;
    let mut parsed = ParsedPaintDefinition::default();
    for (key, value) in pairs {
        let field = match key {
            vm::Value::String(s) => s.with_bytes(ctx, |bytes| {
                if std::str::from_utf8(bytes).is_err() {
                    return Err(HostError::raw("error converting Lua string to UTF-8"));
                }
                Ok(match_paint_field(bytes).filter(|field| !matches!(field, PaintField::Copy)))
            })??,
            // Match facade `String::from_lua`: numbers coerce to strings and
            // do not match any Paint field name, so ignore them cleanly.
            vm::Value::Integer(_) | vm::Value::Number(_) => None,
            other => {
                if let Some(grad) = parsed.gradient.take() {
                    let _ = crate::luau::with_lent_vm_result(ctx, move || {
                        drop(grad);
                        Ok(())
                    });
                }
                return Err(HostError::raw(format!(
                    "error converting Lua {} to String",
                    other.type_name()
                )));
            }
        };
        let Some(field) = field else {
            continue;
        };
        match parse_paint_field_update(ctx, field, &value, false) {
            Ok(Some(update)) => {
                let prev_grad = if matches!(update, ParsedPaintField::Gradient(_)) {
                    parsed.gradient.take()
                } else {
                    None
                };
                parsed.apply_parsed_field(update);
                if let Some(prev) = prev_grad {
                    crate::luau::with_lent_vm_result(ctx, move || {
                        drop(prev);
                        Ok(())
                    })?;
                }
            }
            Ok(None) => {}
            Err(err) => {
                if let Some(grad) = parsed.gradient.take() {
                    let _ = crate::luau::with_lent_vm_result(ctx, move || {
                        drop(grad);
                        Ok(())
                    });
                }
                return Err(err);
            }
        }
    }
    Ok(parsed)
}

enum ParsedPaintField {
    Update(PaintUpdate),
    Gradient(Option<ScriptedGradient>),
}

#[inline(never)]
fn parse_paint_field_update(
    ctx: &mut HostCtx<'_>,
    field: PaintField,
    value: &vm::Value,
    is_setter: bool,
) -> std::result::Result<Option<ParsedPaintField>, HostError> {
    let update = match field {
        PaintField::Style => PaintUpdate::Style(parse_style_vm(ctx, value)?),
        PaintField::Join => PaintUpdate::Join(parse_join_vm(ctx, value)?),
        PaintField::Cap => PaintUpdate::Cap(parse_cap_vm(ctx, value)?),
        PaintField::Thickness | PaintField::Feather => {
            let (name, report_name) = match field {
                PaintField::Thickness => ("thickness", "paint.thickness"),
                _ => ("feather", "paint.feather"),
            };
            let number = if is_setter {
                check_f32_setter_vm(ctx, value)?
            } else {
                number_value_vm(value, name)?
            };
            if !number.is_finite() {
                report_non_finite_vm(ctx, report_name, "was ignored", &format!("{number}"))?;
                return Ok(None);
            }
            match field {
                PaintField::Thickness => PaintUpdate::Thickness(number),
                _ => PaintUpdate::Feather(number),
            }
        }
        PaintField::BlendMode => PaintUpdate::BlendMode(parse_blend_mode_vm(ctx, value)?),
        PaintField::Gradient => {
            return Ok(Some(ParsedPaintField::Gradient(extract_gradient_vm(
                ctx, value,
            )?)));
        }
        PaintField::GradientTransform => {
            let transform = extract_mat2d_vm(ctx, value)?;
            if let Some(values) = non_finite_matrix(&transform) {
                report_non_finite_vm(
                    ctx,
                    "paint.gradientTransform",
                    "was ignored",
                    &format!("the matrix {values}"),
                )?;
                return Ok(None);
            }
            PaintUpdate::GradientTransform(transform)
        }
        PaintField::Color => PaintUpdate::Color(color_value_vm(value)?),
        PaintField::Copy => return Ok(None),
    };
    Ok(Some(ParsedPaintField::Update(update)))
}

impl ScriptedPaint {
    fn from_render_paint(render_paint: Box<dyn RenderPaintTrait>, frame_id: Option<u64>) -> Self {
        Self {
            context: RendererBindings::default(),
            render_paint: Rc::new(SharedRenderPaint::new(render_paint, frame_id)),
            shared_cached: false,
            factory_epoch: 0,
            writing: Cell::new(false),
            style: RenderPaintStyle::Fill,
            color: 0xff00_0000,
            thickness: 1.0,
            join: StrokeJoin::Miter,
            cap: StrokeCap::Butt,
            feather: 0.0,
            blend_mode: BlendMode::SrcOver,
            gradient: GradientSlot::default(),
            gradient_transform: Mat2D::IDENTITY,
        }
    }

    fn from_definition(
        context: RendererBindings,
        render_paint: Rc<SharedRenderPaint>,
        shared_cached: bool,
        factory_epoch: u64,
        def: ParsedPaintDefinition,
    ) -> Self {
        Self {
            context,
            render_paint,
            shared_cached,
            factory_epoch,
            writing: Cell::new(false),
            style: def.style,
            color: def.color,
            thickness: def.thickness,
            join: def.join,
            cap: def.cap,
            feather: def.feather,
            blend_mode: def.blend_mode,
            gradient: Rc::new(RefCell::new(def.gradient)),
            gradient_transform: def.gradient_transform,
        }
    }

    #[cfg(test)]
    fn new(factory: &mut dyn RenderFactory) -> Self {
        Self::from_render_paint(factory.make_render_paint(), None)
    }

    fn with_context(mut self, context: RendererBindings) -> Self {
        self.context = context;
        self
    }

    fn from_render_paint_and_snapshot(
        mut render_paint: Box<dyn RenderPaintTrait>,
        snapshot: PaintSnapshot,
        frame_id: Option<u64>,
    ) -> Self {
        render_paint.style(snapshot.style);
        render_paint.color(snapshot.color);
        render_paint.thickness(snapshot.thickness);
        render_paint.join(snapshot.join);
        render_paint.cap(snapshot.cap);
        render_paint.feather(snapshot.feather);
        render_paint.blend_mode(snapshot.blend_mode);
        render_paint.additiveness(
            nux_kernels::blend_mode::additiveness_for(
                snapshot.blend_mode,
                255,
            ),
        );
        render_paint.shader(snapshot.gradient.as_ref().map(|gradient| &*gradient.shader));
        render_paint.shader_transform(snapshot.gradient_transform);
        Self {
            context: snapshot.context,
            render_paint: Rc::new(SharedRenderPaint::new(render_paint, frame_id)),
            shared_cached: false,
            factory_epoch: 0,
            writing: Cell::new(false),
            style: snapshot.style,
            color: snapshot.color,
            thickness: snapshot.thickness,
            join: snapshot.join,
            cap: snapshot.cap,
            feather: snapshot.feather,
            blend_mode: snapshot.blend_mode,
            gradient: Rc::new(RefCell::new(snapshot.gradient)),
            gradient_transform: snapshot.gradient_transform,
        }
    }

    #[cfg(test)]
    fn copy_from(factory: &mut dyn RenderFactory, source: &Self) -> Self {
        let snapshot = PaintSnapshot::from_paint(source);
        Self::from_render_paint_and_snapshot(factory.make_render_paint(), snapshot, None)
    }

    #[inline(never)]
    fn apply_definition_vm(
        &mut self,
        ctx: &mut HostCtx<'_>,
        definition: &vm::Table,
    ) -> std::result::Result<(), HostError> {
        let pairs = definition.pairs::<vm::Value, vm::Value>(ctx)?;
        for (key, value) in pairs {
            let field = match key {
                vm::Value::String(s) => s.with_bytes(ctx, |bytes| {
                    if std::str::from_utf8(bytes).is_err() {
                        return Err(HostError::raw("error converting Lua string to UTF-8"));
                    }
                    Ok(match_paint_field(bytes).filter(|field| !matches!(field, PaintField::Copy)))
                })??,
                // Match facade `String::from_lua`: numbers coerce to strings and
                // do not match any Paint field name, so ignore them cleanly.
                vm::Value::Integer(_) | vm::Value::Number(_) => None,
                other => {
                    return Err(HostError::raw(format!(
                        "error converting Lua {} to String",
                        other.type_name()
                    )));
                }
            };
            let Some(field) = field else {
                continue;
            };
            match parse_paint_field_update(ctx, field, &value, false)? {
                Some(ParsedPaintField::Update(update)) => {
                    apply_paint_update_direct(ctx, self, update)?;
                }
                Some(ParsedPaintField::Gradient(gradient)) => {
                    apply_paint_gradient(ctx, &self.render_paint, &self.gradient, gradient)?;
                }
                None => {}
            }
        }
        Ok(())
    }

    #[cfg(test)]
    fn set_blend_mode(&mut self, blend_mode: BlendMode) {
        self.blend_mode = blend_mode;
        if let Ok(mut paint) = self.render_paint.paint.try_borrow_mut() {
            paint.blend_mode(blend_mode);
            paint.additiveness(
                nux_kernels::blend_mode::additiveness_for(blend_mode, 255),
            );
        }
    }
}

struct PaintSnapshot {
    context: RendererBindings,
    style: RenderPaintStyle,
    color: ColorInt,
    thickness: f32,
    join: StrokeJoin,
    cap: StrokeCap,
    feather: f32,
    blend_mode: BlendMode,
    gradient: Option<ScriptedGradient>,
    gradient_transform: Mat2D,
}

impl PaintSnapshot {
    fn from_paint(source: &ScriptedPaint) -> Self {
        Self {
            context: source.context.clone(),
            style: source.style,
            color: source.color,
            thickness: source.thickness,
            join: source.join,
            cap: source.cap,
            feather: source.feather,
            blend_mode: source.blend_mode,
            gradient: source.gradient.try_borrow().ok().and_then(|g| g.clone()),
            gradient_transform: source.gradient_transform,
        }
    }
}

fn check_paint(
    ctx: &mut HostCtx<'_>,
    n: usize,
) -> std::result::Result<Rc<RefCell<ScriptedPaint>>, HostError> {
    match ctx.to_userdata_tagged::<ScriptedPaint>(n, PAINT_USERDATA_TAG) {
        Some(cell) => Ok(cell),
        None => Err(ctx.type_error(n, "Paint")),
    }
}

fn extract_gradient_vm(
    vm: &vm::Vm,
    value: &vm::Value,
) -> std::result::Result<Option<ScriptedGradient>, HostError> {
    if let vm::Value::UserData(ud) = value
        && let Ok(cell) = ud.cell::<ScriptedGradient>(vm)
    {
        let gradient = cell
            .try_borrow()
            .map_err(|_| HostError::new("Gradient is in use"))?
            .clone();
        return Ok(Some(gradient));
    }
    Ok(None)
}

fn extract_mat2d_vm(vm: &vm::Vm, value: &vm::Value) -> std::result::Result<Mat2D, HostError> {
    if let vm::Value::UserData(ud) = value
        && let Ok(cell) = ud.cell::<ScriptedMat2D>(vm)
    {
        let matrix = cell
            .try_borrow()
            .map_err(|_| HostError::new("Mat2D is in use"))?
            .0;
        return Ok(matrix);
    }
    Ok(Mat2D::IDENTITY)
}

fn push_scripted_paint(
    ctx: &mut HostCtx<'_>,
    paint: ScriptedPaint,
) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| ctx.push_userdata_tagged(paint, PAINT_USERDATA_TAG))?;
    Ok(1)
}

fn paint_new(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let bindings = crate::luau::facade_app_data::<RendererBindings>(ctx).unwrap_or_default();
    let (frame_id, render_paint) = crate::luau::with_lent_vm_result(ctx, || {
        bindings
            .with_factory_borrowed(|factory| {
                let frame_id = bindings.resolve_render_frame_id(factory);
                Ok((frame_id, factory.make_render_paint()))
            })
            .map_err(|e| HostError::raw(e.to_string()))
    })?;
    let paint = ScriptedPaint::from_render_paint(render_paint, frame_id).with_context(bindings);
    push_scripted_paint(ctx, paint)
}

fn drop_paint_in_script_boundary(
    ctx: &mut HostCtx<'_>,
    paint: ScriptedPaint,
) -> std::result::Result<(), HostError> {
    crate::luau::with_lent_vm_result(ctx, move || {
        drop(paint);
        Ok(())
    })
}

fn drop_shared_paints_in_script_boundary(
    ctx: &mut HostCtx<'_>,
    paints: Vec<Rc<SharedRenderPaint>>,
) -> std::result::Result<(), HostError> {
    if paints.is_empty() {
        return Ok(());
    }
    crate::luau::with_lent_vm_result(ctx, move || {
        drop(paints);
        Ok(())
    })
}

fn drop_shared_paint_in_script_boundary(
    ctx: &mut HostCtx<'_>,
    paint: Rc<SharedRenderPaint>,
) -> std::result::Result<(), HostError> {
    crate::luau::with_lent_vm_result(ctx, move || {
        drop(paint);
        Ok(())
    })
}

fn paint_with(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let definition = match ctx.value(1)? {
        vm::Value::Table(table) => table,
        _ => return Err(ctx.type_error(1, "table")),
    };
    let parsed = parse_paint_definition_vm(ctx, &definition)?;
    let bindings = crate::luau::facade_app_data::<RendererBindings>(ctx).unwrap_or_default();
    let factory_epoch = bindings.factory_epoch();
    let key = parsed.cache_key();

    if parsed.is_cacheable() && factory_epoch != 0 {
        let frame_id = crate::luau::with_lent_vm_result(ctx, || Ok(bindings.render_frame_id()))?;
        let (lookup, stale) = bindings
            .paint_cache()
            .try_borrow_mut()
            .map(|mut cache| cache.lookup_or_take_recyclable(factory_epoch, key, frame_id))
            .unwrap_or((PaintCacheLookup::Miss, Vec::new()));
        drop_shared_paints_in_script_boundary(ctx, stale)?;

        match lookup {
            PaintCacheLookup::Hit(shared) => {
                let paint = ScriptedPaint::from_definition(
                    bindings,
                    shared,
                    true,
                    factory_epoch,
                    parsed,
                );
                return push_scripted_paint(ctx, paint);
            }
            PaintCacheLookup::Recycled(old_key, recycled) => {
                if old_key != key {
                    let update_res = crate::luau::with_lent_vm_result(ctx, || {
                        let mut paint = recycled
                            .paint
                            .try_borrow_mut()
                            .map_err(|_| paint_in_use_err())?;
                        apply_paint_key_diff(&mut **paint, old_key, key);
                        Ok(())
                    });
                    if let Err(err) = update_res {
                        drop_shared_paint_in_script_boundary(ctx, recycled)?;
                        return Err(err);
                    }
                }
                recycled.mark_used(frame_id);
                let cache_clone = Rc::clone(&recycled);
                let paint = ScriptedPaint::from_definition(
                    bindings.clone(),
                    recycled,
                    true,
                    factory_epoch,
                    parsed,
                );
                if let Err(err) = push_scripted_paint(ctx, paint) {
                    drop_shared_paint_in_script_boundary(ctx, cache_clone)?;
                    return Err(err);
                }
                let evicted = bindings
                    .paint_cache()
                    .try_borrow_mut()
                    .map(|mut cache| cache.insert(factory_epoch, key, cache_clone))
                    .unwrap_or_default();
                drop_shared_paints_in_script_boundary(ctx, evicted)?;
                return Ok(1);
            }
            PaintCacheLookup::Miss => {
                let (frame_id, mut render_paint) = crate::luau::with_lent_vm_result(ctx, || {
                    bindings
                        .with_factory_borrowed(|factory| {
                            let frame_id = bindings.resolve_render_frame_id(factory);
                            Ok((frame_id, factory.make_render_paint()))
                        })
                        .map_err(|e| HostError::raw(e.to_string()))
                })?;
                let render_paint = crate::luau::with_lent_vm_result(ctx, move || {
                    apply_paint_key_diff(&mut *render_paint, PaintCacheKey::DEFAULT, key);
                    Ok(render_paint)
                })?;
                let shared = Rc::new(SharedRenderPaint::new(render_paint, frame_id));
                let cache_clone = Rc::clone(&shared);
                let paint = ScriptedPaint::from_definition(
                    bindings.clone(),
                    shared,
                    true,
                    factory_epoch,
                    parsed,
                );
                if let Err(err) = push_scripted_paint(ctx, paint) {
                    drop_shared_paint_in_script_boundary(ctx, cache_clone)?;
                    return Err(err);
                }
                let evicted = bindings
                    .paint_cache()
                    .try_borrow_mut()
                    .map(|mut cache| cache.insert(factory_epoch, key, cache_clone))
                    .unwrap_or_default();
                drop_shared_paints_in_script_boundary(ctx, evicted)?;
                return Ok(1);
            }
        }
    }

    // Uncached path: paints carrying a gradient, non-identity gradientTransform,
    // or constructed before a persistent factory is installed.
    let (frame_id, render_paint) = match crate::luau::with_lent_vm_result(ctx, || {
        bindings
            .with_factory_borrowed(|factory| {
                let frame_id = bindings.resolve_render_frame_id(factory);
                Ok((frame_id, factory.make_render_paint()))
            })
            .map_err(|e| HostError::raw(e.to_string()))
    }) {
        Ok(paint) => paint,
        Err(err) => {
            if let Some(grad) = parsed.gradient {
                let _ = crate::luau::with_lent_vm_result(ctx, move || {
                    drop(grad);
                    Ok(())
                });
            }
            return Err(err);
        }
    };
    let gradient_for_apply = parsed.gradient.clone();
    let gradient_transform = parsed.gradient_transform;
    let saw_gradient_field = parsed.saw_gradient_field;
    let color_after_gradient = parsed.color_after_gradient;
    let render_paint = match crate::luau::with_lent_vm_result(ctx, move || {
        let mut render_paint = render_paint;
        apply_paint_non_color_diff(&mut *render_paint, PaintCacheKey::DEFAULT, key);
        if saw_gradient_field {
            if color_after_gradient {
                render_paint.shader(gradient_for_apply.as_ref().map(|g| &*g.shader));
                render_paint.color(key.color);
            } else {
                if key.color != PaintCacheKey::DEFAULT.color {
                    render_paint.color(key.color);
                }
                render_paint.shader(gradient_for_apply.as_ref().map(|g| &*g.shader));
            }
        } else if key.color != PaintCacheKey::DEFAULT.color {
            render_paint.color(key.color);
        }
        if gradient_transform != Mat2D::IDENTITY {
            render_paint.shader_transform(gradient_transform);
        }
        drop(gradient_for_apply);
        Ok(render_paint)
    }) {
        Ok(paint) => paint,
        Err(err) => {
            if let Some(grad) = parsed.gradient {
                let _ = crate::luau::with_lent_vm_result(ctx, move || {
                    drop(grad);
                    Ok(())
                });
            }
            return Err(err);
        }
    };
    let shared = Rc::new(SharedRenderPaint::new(render_paint, frame_id));
    let guard_clone = Rc::clone(&shared);
    let paint = ScriptedPaint::from_definition(bindings, shared, false, 0, parsed);
    if let Err(err) = push_scripted_paint(ctx, paint) {
        drop_shared_paint_in_script_boundary(ctx, guard_clone)?;
        return Err(err);
    }
    Ok(1)
}

fn paint_copy(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_paint(ctx, 1)?;
    let definition = if ctx.top() >= 2 {
        match ctx.value(2)? {
            vm::Value::Nil => None,
            vm::Value::Table(table) => Some(table),
            _ => return Err(ctx.type_error(2, "table")),
        }
    } else {
        None
    };
    let snapshot = {
        let this = cell
            .try_borrow()
            .map_err(|_| HostError::new("Paint is in use"))?;
        PaintSnapshot::from_paint(&this)
    };
    let (frame_id, render_paint) = crate::luau::with_lent_vm_result(ctx, || {
        snapshot
            .context
            .with_factory_borrowed(|factory| {
                let frame_id = snapshot.context.resolve_render_frame_id(factory);
                Ok((frame_id, factory.make_render_paint()))
            })
            .map_err(|e| HostError::raw(e.to_string()))
    })?;
    let mut copy = crate::luau::with_lent_vm_result(ctx, || {
        Ok(ScriptedPaint::from_render_paint_and_snapshot(
            render_paint,
            snapshot,
            frame_id,
        ))
    })?;
    if let Some(definition) = definition
        && let Err(err) = copy.apply_definition_vm(ctx, &definition)
    {
        drop_paint_in_script_boundary(ctx, copy)?;
        return Err(err);
    }
    push_scripted_paint(ctx, copy)
}

fn paint_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    super::userdata_tags::dispatch_namecall(ctx, "Paint", &[("copy", paint_copy)])
}

fn paint_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_paint(ctx, 1)?;
    let key = ctx.value(2)?;
    let vm::Value::String(ref s) = key else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    let Some(field) = s.with_bytes(ctx, match_paint_field)? else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    if matches!(field, PaintField::Copy) {
        return super::userdata_tags::push_cached_method(ctx, PAINT_METHODS_KEY, key);
    }
    if matches!(field, PaintField::Gradient) {
        let gradient = {
            let this = cell.try_borrow().map_err(|_| paint_in_use_err())?;
            let slot = this
                .gradient
                .try_borrow()
                .map_err(|_| HostError::new("Gradient is in use"))?;
            slot.clone()
        };
        match gradient {
            Some(gradient) => push_gradient(ctx, gradient)?,
            None => ctx.push(vm::Value::Nil)?,
        }
        return Ok(1);
    }
    if matches!(field, PaintField::GradientTransform) {
        let transform = cell
            .try_borrow()
            .map_err(|_| paint_in_use_err())?
            .gradient_transform;
        push_mat2d(ctx, transform)?;
        return Ok(1);
    }
    let (style, join, cap, thickness, blend_mode, feather, color) = {
        let this = cell.try_borrow().map_err(|_| paint_in_use_err())?;
        (
            this.style,
            this.join,
            this.cap,
            this.thickness,
            this.blend_mode,
            this.feather,
            this.color,
        )
    };
    push_paint_common_field(
        ctx, field, style, join, cap, thickness, blend_mode, feather, color,
    )
}

#[inline(never)]
fn detach_shared_paint_and_apply(
    ctx: &mut HostCtx<'_>,
    cell: &Rc<RefCell<ScriptedPaint>>,
    parsed: ParsedPaintField,
) -> std::result::Result<(), HostError> {
    let mut snapshot = {
        let this = cell.try_borrow().map_err(|_| paint_in_use_err())?;
        PaintSnapshot::from_paint(&this)
    };
    match &parsed {
        ParsedPaintField::Update(PaintUpdate::Style(v)) => snapshot.style = *v,
        ParsedPaintField::Update(PaintUpdate::Join(v)) => snapshot.join = *v,
        ParsedPaintField::Update(PaintUpdate::Cap(v)) => snapshot.cap = *v,
        ParsedPaintField::Update(PaintUpdate::Thickness(v)) => snapshot.thickness = *v,
        ParsedPaintField::Update(PaintUpdate::BlendMode(v)) => snapshot.blend_mode = *v,
        ParsedPaintField::Update(PaintUpdate::Feather(v)) => snapshot.feather = *v,
        ParsedPaintField::Update(PaintUpdate::Color(v)) => snapshot.color = *v,
        ParsedPaintField::Update(PaintUpdate::GradientTransform(v)) => {
            snapshot.gradient_transform = *v;
        }
        ParsedPaintField::Gradient(g) => snapshot.gradient = g.clone(),
    }
    let target_key = PaintCacheKey::from_fields(
        snapshot.style,
        snapshot.color,
        snapshot.thickness,
        snapshot.join,
        snapshot.cap,
        snapshot.feather,
        snapshot.blend_mode,
    );
    let (frame_id, fresh) = match crate::luau::with_lent_vm_result(ctx, || {
        snapshot
            .context
            .with_factory_borrowed(|factory| {
                let frame_id = snapshot.context.resolve_render_frame_id(factory);
                Ok((frame_id, factory.make_render_paint()))
            })
            .map_err(|e| HostError::raw(e.to_string()))
    }) {
        Ok(paint) => paint,
        Err(err) => {
            if let Some(grad) = snapshot.gradient.take() {
                let _ = crate::luau::with_lent_vm_result(ctx, move || {
                    drop(grad);
                    Ok(())
                });
            }
            if let ParsedPaintField::Gradient(Some(grad)) = parsed {
                let _ = crate::luau::with_lent_vm_result(ctx, move || {
                    drop(grad);
                    Ok(())
                });
            }
            return Err(err);
        }
    };
    let gradient_for_apply = snapshot.gradient.clone();
    let gradient_transform = snapshot.gradient_transform;
    let is_gradient_write = matches!(&parsed, ParsedPaintField::Gradient(_));
    let fresh = match crate::luau::with_lent_vm_result(ctx, move || {
        let mut fresh = fresh;
        apply_paint_key_diff(&mut *fresh, PaintCacheKey::DEFAULT, target_key);
        if is_gradient_write {
            // Preserve explicit `p.gradient = nil` (shader(None)) side effects
            // (e.g. RiveRenderPaint resetting simple color to opaque black) so
            // CoW detachment matches uncached `apply_paint_gradient` identically.
            fresh.shader(gradient_for_apply.as_ref().map(|g| &*g.shader));
        } else if let Some(grad) = gradient_for_apply.as_ref() {
            fresh.shader(Some(&*grad.shader));
        }
        if gradient_transform != Mat2D::IDENTITY {
            fresh.shader_transform(gradient_transform);
        }
        drop(gradient_for_apply);
        Ok(fresh)
    }) {
        Ok(paint) => paint,
        Err(err) => {
            if let Some(grad) = snapshot.gradient.take() {
                let _ = crate::luau::with_lent_vm_result(ctx, move || {
                    drop(grad);
                    Ok(())
                });
            }
            if let ParsedPaintField::Gradient(Some(grad)) = parsed {
                let _ = crate::luau::with_lent_vm_result(ctx, move || {
                    drop(grad);
                    Ok(())
                });
            }
            return Err(err);
        }
    };
    let (old_paint, prev_gradient) = {
        let mut this = cell.try_borrow_mut().map_err(|_| paint_in_use_err())?;
        let old_paint = std::mem::replace(
            &mut this.render_paint,
            Rc::new(SharedRenderPaint::new(fresh, frame_id)),
        );
        this.shared_cached = false;
        this.factory_epoch = 0;
        let prev_grad = match parsed {
            ParsedPaintField::Update(update) => {
                apply_cached_paint_update(&mut this, update);
                None
            }
            ParsedPaintField::Gradient(grad) => {
                let mut slot = this
                    .gradient
                    .try_borrow_mut()
                    .map_err(|_| HostError::new("Gradient is in use"))?;
                std::mem::replace(&mut *slot, grad)
            }
        };
        (old_paint, prev_grad)
    };
    crate::luau::with_lent_vm_result(ctx, move || {
        drop(prev_gradient);
        drop(snapshot.gradient);
        drop(old_paint);
        Ok(())
    })
}

#[inline(never)]
fn update_paint_field(
    ctx: &mut HostCtx<'_>,
    cell: &Rc<RefCell<ScriptedPaint>>,
    update: PaintUpdate,
) -> std::result::Result<(), HostError> {
    let render_paint = {
        let this = cell.try_borrow().map_err(|_| paint_in_use_err())?;
        Rc::clone(&this.render_paint)
    };
    let mut paint = render_paint
        .paint
        .try_borrow_mut()
        .map_err(|_| paint_in_use_err())?;
    {
        let mut this = cell.try_borrow_mut().map_err(|_| paint_in_use_err())?;
        apply_cached_paint_update(&mut this, update);
    }
    crate::luau::with_lent_vm_result(ctx, || {
        apply_backend_paint_update(&mut **paint, update);
        Ok(())
    })
}

fn paint_newindex(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_paint(ctx, 1)?;
    let key = ctx.value(2)?;
    let value = ctx.value(3)?;
    let vm::Value::String(ref s) = key else {
        return Err(HostError::new("unknown Paint field"));
    };
    let field: std::result::Result<PaintField, HostError> = s.with_bytes(ctx, |bytes| {
        match_paint_field(bytes)
            .filter(|field| !matches!(field, PaintField::Copy))
            .ok_or_else(|| {
                HostError::new(format!(
                    "unknown field '{}'",
                    String::from_utf8_lossy(bytes)
                ))
            })
    })?;
    let field = field?;
    let Some(parsed) = parse_paint_field_update(ctx, field, &value, true)? else {
        return Ok(0);
    };
    let _write_guard = enter_paint_write_guard(&cell)?;
    let needs_cow_detach = {
        let mut this = cell.try_borrow_mut().map_err(|_| paint_in_use_err())?;
        if this.shared_cached {
            if Rc::strong_count(&this.render_paint) > 1 {
                true
            } else {
                // Evicted from cache and no other Lua handle shares it: claim
                // exclusive ownership without allocating a new backend paint.
                this.shared_cached = false;
                this.factory_epoch = 0;
                false
            }
        } else {
            false
        }
    };
    if needs_cow_detach {
        detach_shared_paint_and_apply(ctx, &cell, parsed)?;
        return Ok(0);
    }
    match parsed {
        ParsedPaintField::Update(update) => update_paint_field(ctx, &cell, update)?,
        ParsedPaintField::Gradient(gradient) => {
            let (render_paint, gradient_slot) = {
                let this = cell.try_borrow().map_err(|_| paint_in_use_err())?;
                (Rc::clone(&this.render_paint), Rc::clone(&this.gradient))
            };
            apply_paint_gradient(ctx, &render_paint, &gradient_slot, gradient)?;
        }
    }
    Ok(0)
}

fn check_f32_setter_vm(ctx: &vm::Vm, value: &vm::Value) -> std::result::Result<f32, HostError> {
    match value {
        vm::Value::Number(v) => Ok(*v as f32),
        vm::Value::Integer(v) => Ok(*v as f32),
        vm::Value::String(s) => s.with_bytes(ctx, |bytes| {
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

fn number_value_vm(value: &vm::Value, name: &str) -> std::result::Result<f32, HostError> {
    match value {
        vm::Value::Integer(value) => Ok(*value as f32),
        vm::Value::Number(value) => Ok(*value as f32),
        _ => Err(HostError::raw(format!("expected numeric {name}"))),
    }
}

fn color_value_vm(value: &vm::Value) -> std::result::Result<ColorInt, HostError> {
    match value {
        vm::Value::Integer(value) => Ok(*value as ColorInt),
        vm::Value::Number(value) => {
            if value.fract() == 0.0
                && value.is_finite()
                && *value >= i64::MIN as f64
                && *value <= i64::MAX as f64
            {
                Ok((*value as i64) as ColorInt)
            } else {
                Ok(*value as ColorInt)
            }
        }
        _ => Err(HostError::raw("expected numeric color")),
    }
}

#[cold]
#[inline(never)]
fn invalid_paint_enum(kind: &str, other: &str) -> HostError {
    HostError::raw(format!("'{other}' is not a valid {kind}"))
}

#[inline(never)]
fn parse_paint_enum_vm(
    ctx: &vm::Vm,
    value: &vm::Value,
    kind: &str,
    names: &[&str],
) -> std::result::Result<usize, HostError> {
    match value {
        vm::Value::String(s) => s.with_bytes(ctx, |bytes| {
            let text =
                std::str::from_utf8(bytes).map_err(|_| HostError::raw("expected UTF-8 string"))?;
            names
                .iter()
                .position(|candidate| *candidate == text)
                .ok_or_else(|| invalid_paint_enum(kind, text))
        })?,
        _ => Err(HostError::raw("expected string")),
    }
}

fn parse_style_vm(
    ctx: &vm::Vm,
    value: &vm::Value,
) -> std::result::Result<RenderPaintStyle, HostError> {
    const VALUES: &[RenderPaintStyle] = &[RenderPaintStyle::Stroke, RenderPaintStyle::Fill];
    let idx = parse_paint_enum_vm(ctx, value, "PaintStyle", &["stroke", "fill"])?;
    VALUES
        .get(idx)
        .copied()
        .ok_or_else(|| HostError::raw("invalid PaintStyle"))
}

pub(super) fn style_name(style: RenderPaintStyle) -> &'static str {
    match style {
        RenderPaintStyle::Stroke => "stroke",
        RenderPaintStyle::Fill => "fill",
    }
}

fn parse_join_vm(ctx: &vm::Vm, value: &vm::Value) -> std::result::Result<StrokeJoin, HostError> {
    const VALUES: &[StrokeJoin] = &[StrokeJoin::Miter, StrokeJoin::Round, StrokeJoin::Bevel];
    let idx = parse_paint_enum_vm(ctx, value, "StrokeJoin", &["miter", "round", "bevel"])?;
    VALUES
        .get(idx)
        .copied()
        .ok_or_else(|| HostError::raw("invalid StrokeJoin"))
}

pub(super) fn join_name(join: StrokeJoin) -> &'static str {
    match join {
        StrokeJoin::Miter => "miter",
        StrokeJoin::Round => "round",
        StrokeJoin::Bevel => "bevel",
    }
}

fn parse_cap_vm(ctx: &vm::Vm, value: &vm::Value) -> std::result::Result<StrokeCap, HostError> {
    const VALUES: &[StrokeCap] = &[StrokeCap::Butt, StrokeCap::Round, StrokeCap::Square];
    let idx = parse_paint_enum_vm(ctx, value, "StrokeCap", &["butt", "round", "square"])?;
    VALUES
        .get(idx)
        .copied()
        .ok_or_else(|| HostError::raw("invalid StrokeCap"))
}

pub(super) fn cap_name(cap: StrokeCap) -> &'static str {
    match cap {
        StrokeCap::Butt => "butt",
        StrokeCap::Round => "round",
        StrokeCap::Square => "square",
    }
}

const BLEND_MODE_NAMES: &[&str] = &[
    "srcOver",
    "additive",
    "screen",
    "overlay",
    "darken",
    "lighten",
    "colorDodge",
    "colorBurn",
    "hardLight",
    "softLight",
    "difference",
    "exclusion",
    "multiply",
    "hue",
    "saturation",
    "color",
    "luminosity",
];

const BLEND_MODE_VALUES: &[BlendMode] = &[
    BlendMode::SrcOver,
    BlendMode::Additive,
    BlendMode::Screen,
    BlendMode::Overlay,
    BlendMode::Darken,
    BlendMode::Lighten,
    BlendMode::ColorDodge,
    BlendMode::ColorBurn,
    BlendMode::HardLight,
    BlendMode::SoftLight,
    BlendMode::Difference,
    BlendMode::Exclusion,
    BlendMode::Multiply,
    BlendMode::Hue,
    BlendMode::Saturation,
    BlendMode::Color,
    BlendMode::Luminosity,
];

fn parse_blend_mode_vm(
    ctx: &vm::Vm,
    value: &vm::Value,
) -> std::result::Result<BlendMode, HostError> {
    let idx = parse_paint_enum_vm(ctx, value, "BlendMode", BLEND_MODE_NAMES)?;
    BLEND_MODE_VALUES
        .get(idx)
        .copied()
        .ok_or_else(|| HostError::raw("invalid BlendMode"))
}

#[inline(never)]
pub(super) fn parse_blend_mode_name(value: &str) -> Result<BlendMode> {
    let idx = BLEND_MODE_NAMES
        .iter()
        .position(|candidate| *candidate == value)
        .ok_or_else(|| Error::runtime(format!("'{value}' is not a valid BlendMode")))?;
    BLEND_MODE_VALUES
        .get(idx)
        .copied()
        .ok_or_else(|| Error::runtime(format!("'{value}' is not a valid BlendMode")))
}

pub(super) fn blend_mode_name(blend_mode: BlendMode) -> &'static str {
    match blend_mode {
        BlendMode::SrcOver => "srcOver",
        BlendMode::Additive => "additive",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::ColorDodge => "colorDodge",
        BlendMode::ColorBurn => "colorBurn",
        BlendMode::HardLight => "hardLight",
        BlendMode::SoftLight => "softLight",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Multiply => "multiply",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
    }
}

#[cfg(test)]
mod upstream_blend_mode_tests {
    use super::ScriptedPaint;
    use nux_render_api::*;
    use std::any::Any;

    struct RecordingPaint {
        blend: BlendMode,
        additive: f32,
    }

    impl RenderPaint for RecordingPaint {
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn style(&mut self, _: RenderPaintStyle) {}
        fn color(&mut self, _: ColorInt) {}
        fn thickness(&mut self, _: f32) {}
        fn join(&mut self, _: StrokeJoin) {}
        fn cap(&mut self, _: StrokeCap) {}
        fn feather(&mut self, _: f32) {}
        fn additiveness(&mut self, value: f32) {
            self.additive = value;
        }
        fn blend_mode(&mut self, value: BlendMode) {
            self.blend = value;
        }
        fn shader(&mut self, _: Option<&dyn RenderShader>) {}
        fn shader_transform(&mut self, _: Mat2D) {}
        fn invalidate_stroke(&mut self) {}
    }

    struct RecordingFactory(NullFactory);
    impl Factory for RecordingFactory {
        fn make_render_buffer(
            &mut self,
            kind: RenderBufferType,
            flags: RenderBufferFlags,
            size: usize,
        ) -> Box<dyn RenderBuffer> {
            self.0.make_render_buffer(kind, flags, size)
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
            self.0.make_linear_gradient(sx, sy, ex, ey, colors, stops)
        }
        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            radius: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.0.make_radial_gradient(cx, cy, radius, colors, stops)
        }
        fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
            self.0.make_render_path(path, fill)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.0.make_empty_render_path()
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            Box::new(RecordingPaint {
                blend: BlendMode::SrcOver,
                additive: 0.0,
            })
        }
        fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.0.decode_image(data)
        }
    }

    fn recorded(paint: &ScriptedPaint) -> std::cell::Ref<'_, RecordingPaint> {
        std::cell::Ref::map(paint.render_paint.paint.borrow(), |paint| {
            paint
                .as_any()
                .downcast_ref::<RecordingPaint>()
                .expect("recording render paint")
        })
    }

    // tests/unit_tests/runtime/blend_mode_test.cpp at 3d0d3f56.
    #[test]
    fn a_scripted_paint_sets_additiveness_alongside_the_mode() {
        let mut factory = RecordingFactory(NullFactory::new());
        let mut paint = ScriptedPaint::new(&mut factory);
        let _ = recorded(&paint);

        paint.set_blend_mode(BlendMode::Additive);
        assert_eq!(recorded(&paint).blend, BlendMode::Additive);
        assert!((recorded(&paint).additive - 1.0).abs() <= 100.0 * f32::EPSILON);

        paint.set_blend_mode(BlendMode::Multiply);
        assert_eq!(recorded(&paint).blend, BlendMode::Multiply);
        assert_eq!(recorded(&paint).additive, 0.0);

        paint.set_blend_mode(BlendMode::Additive);
        let clone = ScriptedPaint::copy_from(&mut factory, &paint);
        assert_eq!(recorded(&clone).blend, BlendMode::Additive);
        assert!((recorded(&clone).additive - 1.0).abs() <= 100.0 * f32::EPSILON);
    }
}

#[cfg(all(test, feature = "compiler"))]
mod host_ctx_regression_tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::vm::{ScriptVm, ScriptingLogLevel};
    use nux_render_api::{NullFactory, PersistentFactory};

    #[test]
    fn signed_packed_colors_are_preserved_across_paint_paths() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(NullFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        let (from_with, from_setter, from_copy, from_unsigned): (u32, u32, u32, u32) = vm
            .eval(
                r#"
                local a = Paint.with({ color = -65536 })
                local b = Paint.new()
                b.color = -65536
                local c = b:copy({ color = -1 })
                local d = Paint.with({ color = 0xff112233 })
                return a.color, b.color, c.color, d.color
                "#,
            )
            .unwrap();

        assert_eq!(from_with, 0xffff_0000);
        assert_eq!(from_setter, 0xffff_0000);
        assert_eq!(from_copy, 0xffff_ffff);
        assert_eq!(from_unsigned, 0xff11_2233);
    }

    #[test]
    fn paint_factory_borrow_conflict_stays_inside_script_error_boundary() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(NullFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        vm.eval::<()>("existing_paint = Paint.new()").unwrap();
        {
            let _held = factory.borrow_mut();
            let (ok_new, ok_with, ok_copy): (bool, bool, bool) = vm
                .eval(
                    r#"
                    local ok1 = pcall(Paint.new)
                    local ok2 = pcall(Paint.with, { thickness = 2 })
                    local ok3 = pcall(function() return existing_paint:copy() end)
                    return ok1, ok2, ok3
                    "#,
                )
                .unwrap();
            assert!(!ok_new, "Paint.new must fail while factory is borrowed");
            assert!(!ok_with, "Paint.with must fail while factory is borrowed");
            assert!(!ok_copy, "paint:copy must fail while factory is borrowed");
        }

        // Interpreter state remains intact after the borrow conflict clears.
        let thickness: f32 = vm
            .eval("local p = Paint.with({ thickness = 7 }); return p.thickness")
            .unwrap();
        assert_eq!(thickness, 7.0);
    }

    #[test]
    fn non_finite_warning_sink_can_inspect_lua_vm_on_paint_and_gradient() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(NullFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        vm.lua().globals().set("ctx_tag", "frame-42").unwrap();

        let observed: Rc<RefCell<Vec<(ScriptingLogLevel, Result<String, String>, String)>>> =
            Rc::new(RefCell::new(Vec::new()));
        let observed_sink = Rc::clone(&observed);
        let lua_for_sink = vm.lua().clone();
        vm.set_log_sink(move |level, bytes| {
            let tag = lua_for_sink
                .globals()
                .get::<String>("ctx_tag")
                .map_err(|e| e.to_string());
            observed_sink.borrow_mut().push((
                level,
                tag,
                String::from_utf8_lossy(bytes).into_owned(),
            ));
        });

        vm.eval::<()>(
            r#"
            local nan = 0 / 0
            local p = Paint.new()
            p.thickness = nan
            p.feather = nan
            p.gradientTransform = Mat2D.values(nan, 0, 0, 1, 0, 0)
            local _ = Gradient.linear(Vector.xy(nan, 0), Vector.xy(1, 0), {
                { position = 0, color = 0xff000000 },
                { position = 1, color = 0xffffffff },
            })
            "#,
        )
        .unwrap();

        let warnings = observed.borrow();
        assert_eq!(warnings.len(), 4, "expected 4 warnings, got: {warnings:?}");
        for (level, tag, message) in warnings.iter() {
            assert_eq!(*level, ScriptingLogLevel::Warn);
            assert_eq!(
                tag.as_deref(),
                Ok("frame-42"),
                "warning sink failed to inspect Lua VM on warning: {message}"
            );
        }
    }

    #[test]
    fn paint_definition_ignores_integer_and_numeric_keys() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(NullFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        let (thickness, feather, bad_key_ok): (f32, f32, bool) = vm
            .eval(
                r#"
                local a = Paint.with({ [1] = "ignored", [2.5] = "also-ignored", thickness = 4 })
                local b = a:copy({ [1] = "ignored", feather = 2 })
                local ok = pcall(Paint.with, { [true] = "invalid" })
                return a.thickness, b.feather, ok
                "#,
            )
            .unwrap();

        assert_eq!(thickness, 4.0);
        assert_eq!(feather, 2.0);
        assert!(!bad_key_ok);
    }

    #[test]
    fn gradient_unknown_fields_return_nil() {
        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(NullFactory::new());
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        let (direct_nil, via_paint_nil, write_ok): (bool, bool, bool) = vm
            .eval(
                r#"
                local g = Gradient.linear(Vector.xy(0, 0), Vector.xy(10, 0), {
                    { position = 0, color = 0xff000000 },
                    { position = 1, color = 0xffffffff },
                })
                local p = Paint.with({ gradient = g })
                local ok = pcall(function() g.unknown = 1 end)
                return g.unknown == nil, p.gradient.unknown == nil, ok
                "#,
            )
            .unwrap();

        assert!(direct_nil);
        assert!(via_paint_nil);
        assert!(!write_ok);
    }

    #[test]
    fn paint_factory_can_inspect_lua_vm_during_make_render_paint() {
        use nux_render_api::*;

        struct InspectingFactory {
            inner: NullFactory,
            lua: crate::luau::Lua,
            seen: Rc<RefCell<Vec<Result<String, String>>>>,
        }

        impl Factory for InspectingFactory {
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
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                let tag = self
                    .lua
                    .globals()
                    .get::<String>("factory_tag")
                    .map_err(|e| e.to_string());
                self.seen.borrow_mut().push(tag);
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        vm.lua().globals().set("factory_tag", "ok-tag").unwrap();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut factory = PersistentFactory::new(InspectingFactory {
            inner: NullFactory::new(),
            lua: vm.lua().clone(),
            seen: Rc::clone(&seen),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        vm.eval::<()>(
            r#"
            local a = Paint.new()
            local b = Paint.with({ thickness = 3 })
            local _ = b:copy({ feather = 1 })
            "#,
        )
        .unwrap();

        let seen = seen.borrow();
        assert_eq!(seen.len(), 3);
        for entry in seen.iter() {
            assert_eq!(entry.as_deref(), Ok("ok-tag"));
        }
    }

    #[cfg(panic = "unwind")]
    #[test]
    fn panicking_render_paint_setter_is_caught_inside_script_boundary() {
        use nux_render_api::*;
        use std::any::Any;

        struct PanickingPaint;
        impl RenderPaint for PanickingPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, _: ColorInt) {}
            fn thickness(&mut self, value: f32) {
                if value > 2.0 {
                    panic!("custom paint thickness rejected");
                }
            }
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }

        struct PanickingFactory(NullFactory);
        impl Factory for PanickingFactory {
            fn make_render_buffer(
                &mut self,
                kind: RenderBufferType,
                flags: RenderBufferFlags,
                size: usize,
            ) -> Box<dyn RenderBuffer> {
                self.0.make_render_buffer(kind, flags, size)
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
                self.0.make_linear_gradient(sx, sy, ex, ey, colors, stops)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                radius: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.0.make_radial_gradient(cx, cy, radius, colors, stops)
            }
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.0.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.0.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                Box::new(PanickingPaint)
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.0.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(PanickingFactory(NullFactory::new()));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        let (ok_set, ok_with, ok_copy, after): (bool, bool, bool, i32) = vm
            .eval(
                r#"
                local p = Paint.new()
                local ok1 = pcall(function() p.thickness = 5 end)
                local ok2 = pcall(Paint.with, { thickness = 5 })
                local ok3 = pcall(function() return p:copy({ thickness = 5 }) end)
                return ok1, ok2, ok3, 1 + 2
                "#,
            )
            .unwrap();

        assert!(!ok_set);
        assert!(!ok_with);
        assert!(!ok_copy);
        assert_eq!(after, 3);
    }

    #[test]
    fn paint_setters_lend_vm_and_copy_releases_factory_before_applying_fields() {
        use nux_render_api::*;
        use std::any::Any;

        struct ReentrantPaint {
            lua: crate::luau::Lua,
            factory: Option<PersistentFactoryContext>,
            seen: Rc<RefCell<Vec<(Result<String, String>, bool)>>>,
        }

        impl ReentrantPaint {
            fn record(&self) {
                let tag = self
                    .lua
                    .globals()
                    .get::<String>("setter_tag")
                    .map_err(|e| e.to_string());
                let factory_free = self
                    .factory
                    .as_ref()
                    .is_some_and(|f| f.try_with_factory(|_| ()).is_some());
                self.seen.borrow_mut().push((tag, factory_free));
            }
        }

        impl RenderPaint for ReentrantPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {
                self.record();
            }
            fn color(&mut self, _: ColorInt) {
                self.record();
            }
            fn thickness(&mut self, _: f32) {
                self.record();
            }
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {
                self.record();
            }
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }

        struct ReentrantFactory {
            inner: NullFactory,
            lua: crate::luau::Lua,
            self_ctx: Rc<RefCell<Option<PersistentFactoryContext>>>,
            seen: Rc<RefCell<Vec<(Result<String, String>, bool)>>>,
        }

        impl Factory for ReentrantFactory {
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
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                Box::new(ReentrantPaint {
                    lua: self.lua.clone(),
                    factory: self.self_ctx.borrow().clone(),
                    seen: Rc::clone(&self.seen),
                })
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        vm.lua().globals().set("setter_tag", "debug label").unwrap();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let self_ctx = Rc::new(RefCell::new(None));
        let mut factory = PersistentFactory::new(ReentrantFactory {
            inner: NullFactory::new(),
            lua: vm.lua().clone(),
            self_ctx: Rc::clone(&self_ctx),
            seen: Rc::clone(&seen),
        });
        *self_ctx.borrow_mut() = factory.persistent_context();
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        vm.eval::<()>(
            r#"
            local a = Paint.new()
            a.thickness = 4
            local b = Paint.with({ color = 0xff112233 })
            local _ = b:copy({ feather = 2 })
            "#,
        )
        .unwrap();

        let seen = seen.borrow();
        // 1 (a.thickness) + 1 (Paint.with color) + 4 (copy snapshot: style, color, thickness, feather) + 1 (copy override feather) = 7
        assert_eq!(
            seen.len(),
            7,
            "expected 7 setter observations, got: {seen:?}"
        );
        for (tag, factory_free) in seen.iter() {
            assert_eq!(tag.as_deref(), Ok("debug label"));
            assert!(
                *factory_free,
                "factory must not remain borrowed during RenderPaint setters"
            );
        }
    }

    #[test]
    fn reentrant_paint_write_is_rejected_without_desyncing_cached_fields() {
        use nux_render_api::*;
        use std::any::Any;

        struct ReenteringPaint {
            lua: crate::luau::Lua,
            nested_outcomes: Rc<RefCell<Vec<bool>>>,
        }

        impl RenderPaint for ReenteringPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, _: ColorInt) {}
            fn thickness(&mut self, _: f32) {
                if let Ok(hook) = self.lua.globals().get::<crate::luau::Function>("reenter")
                    && let Ok((ok_color, ok_grad)) = hook.call::<(bool, bool)>(())
                {
                    self.nested_outcomes.borrow_mut().push(ok_color);
                    self.nested_outcomes.borrow_mut().push(ok_grad);
                }
            }
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }

        struct ReenteringFactory {
            inner: NullFactory,
            lua: crate::luau::Lua,
            nested_outcomes: Rc<RefCell<Vec<bool>>>,
        }

        impl Factory for ReenteringFactory {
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
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                Box::new(ReenteringPaint {
                    lua: self.lua.clone(),
                    nested_outcomes: Rc::clone(&self.nested_outcomes),
                })
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let nested_outcomes = Rc::new(RefCell::new(Vec::new()));
        let mut factory = PersistentFactory::new(ReenteringFactory {
            inner: NullFactory::new(),
            lua: vm.lua().clone(),
            nested_outcomes: Rc::clone(&nested_outcomes),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        let (color_after, grad_nil): (u32, bool) = vm
            .eval(
                r#"
                local p = Paint.new()
                local g = Gradient.linear(Vector.xy(0, 0), Vector.xy(10, 0), {
                    { position = 0, color = 0xff000000 },
                    { position = 1, color = 0xffffffff },
                })
                function reenter()
                    local ok_color = pcall(function() p.color = 0xff00ff00 end)
                    local ok_grad = pcall(function() p.gradient = g end)
                    return ok_color, ok_grad
                end
                p.thickness = 9
                return p.color, p.gradient == nil
                "#,
            )
            .unwrap();

        assert_eq!(nested_outcomes.borrow().as_slice(), &[false, false]);
        assert_eq!(color_after, 0xff00_0000);
        assert!(grad_nil);
    }

    #[cfg(panic = "unwind")]
    #[test]
    fn replaced_gradient_drop_panic_is_caught_inside_script_boundary() {
        use nux_render_api::*;
        use std::any::Any;

        struct PanickingShader(Box<dyn RenderShader>);
        impl RenderShader for PanickingShader {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn retain_shader(&self) -> Rc<dyn RenderShader> {
                self.0.retain_shader()
            }
            fn shader_identity(&self) -> usize {
                self.0.shader_identity()
            }
        }
        impl Drop for PanickingShader {
            fn drop(&mut self) {
                panic!("custom shader drop panic");
            }
        }

        struct PanickingShaderFactory(NullFactory);
        impl Factory for PanickingShaderFactory {
            fn make_render_buffer(
                &mut self,
                kind: RenderBufferType,
                flags: RenderBufferFlags,
                size: usize,
            ) -> Box<dyn RenderBuffer> {
                self.0.make_render_buffer(kind, flags, size)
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
                Box::new(PanickingShader(
                    self.0.make_linear_gradient(sx, sy, ex, ey, colors, stops),
                ))
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                radius: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.0.make_radial_gradient(cx, cy, radius, colors, stops)
            }
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.0.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.0.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.0.make_render_paint()
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.0.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let mut factory = PersistentFactory::new(PanickingShaderFactory(NullFactory::new()));
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        vm.eval::<()>(
            r#"
            p = Paint.new()
            do
                local g = Gradient.linear(Vector.xy(0, 0), Vector.xy(10, 0), {
                    { position = 0, color = 0xff000000 },
                    { position = 1, color = 0xffffffff },
                })
                p.gradient = g
            end
            "#,
        )
        .unwrap();
        // Collect the temporary Lua userdata holding `g` so `p.gradient` owns
        // the last reference to `PanickingShader`.
        vm.lua().gc_collect().unwrap();

        let (ok, after): (bool, i32) = vm
            .eval(
                r#"
                local ok = pcall(function() p.gradient = nil end)
                return ok, 20 + 22
                "#,
            )
            .unwrap();
        assert!(!ok, "shader drop panic must be caught by pcall");
        assert_eq!(after, 42);
    }

    #[test]
    fn failed_paint_with_and_copy_drop_paint_inside_lent_vm() {
        use nux_render_api::*;
        use std::any::Any;

        struct InspectingDropPaint {
            lua: crate::luau::Lua,
            seen: Rc<RefCell<Vec<Result<String, String>>>>,
        }
        impl RenderPaint for InspectingDropPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, _: ColorInt) {}
            fn thickness(&mut self, _: f32) {}
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }
        impl Drop for InspectingDropPaint {
            fn drop(&mut self) {
                let tag = self
                    .lua
                    .globals()
                    .get::<String>("drop_tag")
                    .map_err(|e| e.to_string());
                self.seen.borrow_mut().push(tag);
            }
        }

        struct InspectingDropFactory {
            inner: NullFactory,
            lua: crate::luau::Lua,
            seen: Rc<RefCell<Vec<Result<String, String>>>>,
        }
        impl Factory for InspectingDropFactory {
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
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                Box::new(InspectingDropPaint {
                    lua: self.lua.clone(),
                    seen: Rc::clone(&self.seen),
                })
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        vm.lua().globals().set("drop_tag", "drop-ok").unwrap();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut factory = PersistentFactory::new(InspectingDropFactory {
            inner: NullFactory::new(),
            lua: vm.lua().clone(),
            seen: Rc::clone(&seen),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        let (ok_with, ok_copy): (bool, bool) = vm
            .eval(
                r#"
                base_paint = Paint.new()
                local ok1 = pcall(Paint.with, { style = "not-a-style" })
                local ok2 = pcall(function() return base_paint:copy({ style = "not-a-style" }) end)
                return ok1, ok2
                "#,
            )
            .unwrap();
        assert!(!ok_with);
        assert!(!ok_copy);
        // Invalid `Paint.with` definitions reject during parsing before allocating
        // a backend `RenderPaint`, while `paint:copy` allocates first and drops
        // inside the lent VM boundary.
        {
            let seen = seen.borrow();
            assert_eq!(
                seen.len(),
                1,
                "expected only failed paint:copy to drop a backend paint, got: {seen:?}"
            );
            assert_eq!(seen[0].as_deref(), Ok("drop-ok"));
        }

        // Also verify `Paint.with` drops any backend paint it *does* allocate
        // (e.g. userdata OOM after `make_render_paint`) inside the lent VM boundary.
        let trigger: crate::luau::Function = vm
            .eval(
                r#"
                local def = { color = 0xff112233 }
                return function()
                    return pcall(Paint.with, def)
                end
                "#,
            )
            .unwrap();
        let used = vm.lua().used_memory();
        let prev_limit = vm.lua().set_memory_limit(used.saturating_add(16)).unwrap();
        let outcome: crate::luau::Result<(bool, crate::luau::Value)> = trigger.call(());
        let _ = vm.lua().set_memory_limit(prev_limit);
        if let Ok((ok, _)) = outcome {
            assert!(!ok, "Paint.with must fail at tight memory limit");
        }
        let seen = seen.borrow();
        assert_eq!(
            seen.len(),
            2,
            "expected failed Paint.with post-allocation drop inside lent VM, got: {seen:?}"
        );
        for entry in seen.iter() {
            assert_eq!(entry.as_deref(), Ok("drop-ok"));
        }
    }

    #[cfg(panic = "unwind")]
    #[test]
    fn failed_paint_construction_drop_panic_is_caught_inside_script_boundary() {
        use nux_render_api::*;
        use std::any::Any;
        use std::cell::Cell;

        struct PanickingDropPaint {
            armed: Rc<Cell<bool>>,
        }
        impl RenderPaint for PanickingDropPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, _: ColorInt) {}
            fn thickness(&mut self, _: f32) {}
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }
        impl Drop for PanickingDropPaint {
            fn drop(&mut self) {
                if self.armed.get() {
                    panic!("custom paint drop panic");
                }
            }
        }

        struct PanickingDropFactory {
            inner: NullFactory,
            armed: Rc<Cell<bool>>,
        }
        impl Factory for PanickingDropFactory {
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
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                Box::new(PanickingDropPaint {
                    armed: Rc::clone(&self.armed),
                })
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let armed = Rc::new(Cell::new(false));
        let mut factory = PersistentFactory::new(PanickingDropFactory {
            inner: NullFactory::new(),
            armed: Rc::clone(&armed),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        vm.eval::<()>("base_paint = Paint.new()").unwrap();
        armed.set(true);
        let (ok_with, ok_copy, after): (bool, bool, i32) = vm
            .eval(
                r#"
                local ok1 = pcall(Paint.with, { style = "not-a-style" })
                local ok2 = pcall(function() return base_paint:copy({ style = "not-a-style" }) end)
                return ok1, ok2, 30 + 12
                "#,
            )
            .unwrap();
        armed.set(false);
        assert!(!ok_with);
        assert!(!ok_copy);
        assert_eq!(after, 42);
    }

    #[cfg(panic = "unwind")]
    #[test]
    fn paint_userdata_allocation_oom_drop_panic_is_caught_inside_script_boundary() {
        use nux_render_api::*;
        use std::any::Any;
        use std::cell::Cell;

        struct OomDropPaint {
            armed: Rc<Cell<bool>>,
        }
        impl RenderPaint for OomDropPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, _: ColorInt) {}
            fn thickness(&mut self, _: f32) {}
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }
        impl Drop for OomDropPaint {
            fn drop(&mut self) {
                if self.armed.get() {
                    panic!("oom paint drop panic");
                }
            }
        }

        struct OomDropFactory {
            inner: NullFactory,
            armed: Rc<Cell<bool>>,
        }
        impl Factory for OomDropFactory {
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
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                Box::new(OomDropPaint {
                    armed: Rc::clone(&self.armed),
                })
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let armed = Rc::new(Cell::new(false));
        let mut factory = PersistentFactory::new(OomDropFactory {
            inner: NullFactory::new(),
            armed: Rc::clone(&armed),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        // Pre-compile and hold a function so calling it needs minimal allocations,
        // then tighten the VM memory limit right at its current usage so userdata
        // allocation inside `Paint.new()` rejects and immediately drops the paint.
        let trigger: crate::luau::Function = vm
            .eval(
                r#"
                return function()
                    return pcall(Paint.new)
                end
                "#,
            )
            .unwrap();
        let used = vm.lua().used_memory();
        let prev_limit = vm.lua().set_memory_limit(used.saturating_add(16)).unwrap();
        armed.set(true);
        let outcome: crate::luau::Result<(bool, crate::luau::Value)> = trigger.call(());
        armed.set(false);
        let _ = vm.lua().set_memory_limit(prev_limit);

        match outcome {
            Ok((ok, _)) => assert!(!ok, "Paint.new must fail at tight memory limit"),
            Err(_) => {}
        }
        let after: i32 = vm.eval("return 21 + 21").unwrap();
        assert_eq!(after, 42);
    }

    #[test]
    fn paint_cache_recycles_blend_mode_and_resets_additiveness() {
        use super::ScriptedPaint;
        use nux_render_api::*;
        use std::any::Any;

        struct TrackingPaint {
            blend: BlendMode,
            additiveness: f32,
            color: ColorInt,
        }
        impl RenderPaint for TrackingPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, value: ColorInt) {
                self.color = value;
            }
            fn thickness(&mut self, _: f32) {}
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn additiveness(&mut self, value: f32) {
                self.additiveness = value;
            }
            fn blend_mode(&mut self, value: BlendMode) {
                self.blend = value;
            }
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }

        struct TrackingFactory {
            inner: NullFactory,
            created: Rc<std::cell::Cell<usize>>,
        }
        impl Factory for TrackingFactory {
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
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.created.set(self.created.get() + 1);
                Box::new(TrackingPaint {
                    blend: BlendMode::SrcOver,
                    additiveness: 0.0,
                    color: 0xff00_0000,
                })
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let created = Rc::new(std::cell::Cell::new(0));
        let mut factory = PersistentFactory::new(TrackingFactory {
            inner: NullFactory::new(),
            created: Rc::clone(&created),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        // Fill all 256 cache slots with Additive paints on frame 1.
        vm.advance_render_frame();
        vm.eval::<()>(
            r#"
            for i = 1, 256 do
                local _ = Paint.with({ color = 0xff000000 + i, blendMode = "additive" })
            end
            "#,
        )
        .unwrap();
        vm.lua().gc_collect().unwrap();
        assert_eq!(created.get(), 256);

        // Advance to frame 2 and request a SrcOver paint: must recycle an additive
        // paint in place (no new make_render_paint) and reset additiveness to 0.0!
        vm.advance_render_frame();
        let recycled_ud: crate::luau::AnyUserData = vm
            .eval(r#"return Paint.with({ color = 0xffabcdef, blendMode = "srcOver" })"#)
            .unwrap();
        assert_eq!(
            created.get(),
            256,
            "expected cross-frame LRU recycle without allocating a 257th paint"
        );
        let scripted = recycled_ud.borrow::<ScriptedPaint>().unwrap();
        let backend = scripted.render_paint.paint.borrow();
        let tracked = backend
            .as_any()
            .downcast_ref::<TrackingPaint>()
            .expect("TrackingPaint");
        assert_eq!(tracked.color, 0xffab_cdef);
        assert_eq!(tracked.blend, BlendMode::SrcOver);
        assert_eq!(
            tracked.additiveness, 0.0,
            "recycling an additive paint into srcOver must reset additiveness to 0.0"
        );
    }

    #[test]
    fn paint_cache_clears_when_factory_context_changes() {
        use nux_render_api::*;
        use std::cell::Cell;

        struct CountingFactory {
            inner: NullFactory,
            created: Rc<Cell<usize>>,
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
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.created.set(self.created.get() + 1);
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let created_a = Rc::new(Cell::new(0));
        let created_b = Rc::new(Cell::new(0));
        let mut factory_a = PersistentFactory::new(CountingFactory {
            inner: NullFactory::new(),
            created: Rc::clone(&created_a),
        });
        let mut factory_b = PersistentFactory::new(CountingFactory {
            inner: NullFactory::new(),
            created: Rc::clone(&created_b),
        });
        vm.install_render_factory(&mut factory_a).unwrap();
        vm.install_rive_globals().unwrap();

        vm.eval::<()>(
            r#"
            local a1 = Paint.with({ color = 0xff123456 })
            local a2 = Paint.with({ color = 0xff123456 })
            "#,
        )
        .unwrap();
        assert_eq!(created_a.get(), 1);
        assert_eq!(created_b.get(), 0);

        // Re-routing the VM's bindings to factory B must invalidate factory A's cache.
        crate::vm::lua_renderer_library::RendererBindings::for_lua(vm.lua())
            .expect("bindings")
            .route_to_import_factory(&mut factory_b);

        vm.eval::<()>(
            r#"
            local b1 = Paint.with({ color = 0xff123456 })
            local b2 = Paint.with({ color = 0xff123456 })
            "#,
        )
        .unwrap();
        assert_eq!(created_a.get(), 1);
        assert_eq!(
            created_b.get(),
            1,
            "switching factory domains must allocate from factory B, never serve factory A's cached paint"
        );
    }

    #[test]
    fn reentrant_cow_detach_write_is_rejected_without_desyncing_cached_paint() {
        use nux_render_api::*;
        use std::any::Any;

        struct ReenteringCowPaint {
            lua: crate::luau::Lua,
            nested_outcomes: Rc<RefCell<Vec<bool>>>,
        }
        impl RenderPaint for ReenteringCowPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, _: ColorInt) {}
            fn thickness(&mut self, value: f32) {
                if (value - 9.0).abs() < f32::EPSILON
                    && let Ok(hook) = self.lua.globals().get::<crate::luau::Function>("reenter_cow")
                    && let Ok(ok_color) = hook.call::<bool>(())
                {
                    self.nested_outcomes.borrow_mut().push(ok_color);
                }
            }
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }

        struct ReenteringCowFactory {
            inner: NullFactory,
            lua: crate::luau::Lua,
            nested_outcomes: Rc<RefCell<Vec<bool>>>,
        }
        impl Factory for ReenteringCowFactory {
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
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                Box::new(ReenteringCowPaint {
                    lua: self.lua.clone(),
                    nested_outcomes: Rc::clone(&self.nested_outcomes),
                })
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let nested_outcomes = Rc::new(RefCell::new(Vec::new()));
        let mut factory = PersistentFactory::new(ReenteringCowFactory {
            inner: NullFactory::new(),
            lua: vm.lua().clone(),
            nested_outcomes: Rc::clone(&nested_outcomes),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        let (p1_color, p1_thick, p2_color, p2_thick): (u32, f32, u32, f32) = vm
            .eval(
                r#"
                local p1 = Paint.with({ color = 0xff112233, thickness = 2 })
                local p2 = Paint.with({ color = 0xff112233, thickness = 2 })
                function reenter_cow()
                    local ok = pcall(function() p1.color = 0xff00ff00 end)
                    return ok
                end
                p1.thickness = 9
                return p1.color, p1.thickness, p2.color, p2.thickness
                "#,
            )
            .unwrap();
        assert_eq!(nested_outcomes.borrow().as_slice(), &[false]);
        assert_eq!(p1_color, 0xff11_2233);
        assert_eq!(p1_thick, 9.0);
        assert_eq!(p2_color, 0xff11_2233);
        assert_eq!(p2_thick, 2.0);
    }

    #[test]
    fn paint_with_preserves_color_and_gradient_iteration_order() {
        use nux_render_api::*;
        use std::any::Any;

        #[derive(Clone, Debug, PartialEq, Eq)]
        enum PaintSource {
            Solid(ColorInt),
            Shader,
        }

        struct OrderTrackingPaint {
            source: Rc<RefCell<PaintSource>>,
        }

        impl RenderPaint for OrderTrackingPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, value: ColorInt) {
                *self.source.borrow_mut() = PaintSource::Solid(value);
            }
            fn thickness(&mut self, _: f32) {}
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, shader: Option<&dyn RenderShader>) {
                if shader.is_some() {
                    *self.source.borrow_mut() = PaintSource::Shader;
                }
            }
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }

        struct OrderTrackingFactory {
            inner: NullFactory,
            sources: Rc<RefCell<Vec<Rc<RefCell<PaintSource>>>>>,
        }

        impl Factory for OrderTrackingFactory {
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
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                let source = Rc::new(RefCell::new(PaintSource::Solid(0xff00_0000)));
                self.sources.borrow_mut().push(Rc::clone(&source));
                Box::new(OrderTrackingPaint { source })
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let sources = Rc::new(RefCell::new(Vec::new()));
        let mut factory = PersistentFactory::new(OrderTrackingFactory {
            inner: NullFactory::new(),
            sources: Rc::clone(&sources),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        // Compare `Paint.with(t)` directly against `Paint.new():copy(t)` for
        // mixed gradient+color tables with both non-default and default black
        // color, ensuring backend paint source matches raw pairs() order.
        let (last_t1, last_t2, last_t3): (String, String, String) = vm
            .eval(
                r#"
                local g = Gradient.linear(Vector.xy(0, 0), Vector.xy(10, 0), {
                    { position = 0, color = 0xffff0000 },
                    { position = 1, color = 0xff0000ff },
                })
                local function last_key(tbl)
                    local last = ""
                    for k, _ in pairs(tbl) do
                        if k == "color" or k == "gradient" then
                            last = k
                        end
                    end
                    return last
                end

                local t1 = {}
                t1.gradient = g
                t1.thickness = 2
                t1.color = 0xff112233
                local _w1 = Paint.with(t1)
                local _c1 = Paint.new():copy(t1)

                local t2 = {}
                t2.gradient = g
                t2.thickness = 2
                t2.color = 0xff000000
                local _w2 = Paint.with(t2)
                local _c2 = Paint.new():copy(t2)

                local t3 = { color = 0xff445566, gradient = g }
                local _w3 = Paint.with(t3)
                local _c3 = Paint.new():copy(t3)

                return last_key(t1), last_key(t2), last_key(t3)
                "#,
            )
            .unwrap();

        // Each (Paint.with, Paint.new, copy) allocates 3 paints: indices [0]=with, [1]=new, [2]=copy.
        let sources = sources.borrow();
        assert_eq!(sources.len(), 9);
        assert_eq!(
            *sources[0].borrow(),
            *sources[2].borrow(),
            "t1 (last={last_t1}) Paint.with must match Paint.new():copy"
        );
        assert_eq!(
            *sources[3].borrow(),
            *sources[5].borrow(),
            "t2 (default black, last={last_t2}) Paint.with must match Paint.new():copy"
        );
        assert_eq!(
            *sources[6].borrow(),
            *sources[8].borrow(),
            "t3 (last={last_t3}) Paint.with must match Paint.new():copy"
        );
        // Verify t1/t2 actually exercised the color-after-gradient path.
        if last_t1 == "color" {
            assert_eq!(*sources[0].borrow(), PaintSource::Solid(0xff11_2233));
        }
        if last_t2 == "color" {
            assert_eq!(*sources[3].borrow(), PaintSource::Solid(0xff00_0000));
        }
    }

    #[test]
    fn cow_detach_gradient_clear_and_explicit_non_gradient_preserve_shader_none_effect() {
        use nux_render_api::*;
        use std::any::Any;

        /// Models `RiveRenderPaint`: `shader(None)` resets solid color to opaque black.
        struct ShaderClearTrackingPaint {
            color: Rc<RefCell<ColorInt>>,
            shader_none_calls: Rc<RefCell<usize>>,
        }

        impl RenderPaint for ShaderClearTrackingPaint {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, value: ColorInt) {
                *self.color.borrow_mut() = value;
            }
            fn thickness(&mut self, _: f32) {}
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn feather(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, shader: Option<&dyn RenderShader>) {
                if shader.is_none() {
                    *self.shader_none_calls.borrow_mut() += 1;
                    *self.color.borrow_mut() = 0xff00_0000;
                }
            }
            fn shader_transform(&mut self, _: Mat2D) {}
            fn invalidate_stroke(&mut self) {}
        }

        struct ShaderClearTrackingFactory {
            inner: NullFactory,
            paints: Rc<RefCell<Vec<(Rc<RefCell<ColorInt>>, Rc<RefCell<usize>>)>>>,
        }

        impl Factory for ShaderClearTrackingFactory {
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
            fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                let color = Rc::new(RefCell::new(0xff00_0000));
                let shader_none_calls = Rc::new(RefCell::new(0));
                self.paints
                    .borrow_mut()
                    .push((Rc::clone(&color), Rc::clone(&shader_none_calls)));
                Box::new(ShaderClearTrackingPaint {
                    color,
                    shader_none_calls,
                })
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let vm = ScriptVm::new();
        let paints = Rc::new(RefCell::new(Vec::new()));
        let mut factory = PersistentFactory::new(ShaderClearTrackingFactory {
            inner: NullFactory::new(),
            paints: Rc::clone(&paints),
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();

        vm.eval::<()>(
            r#"
            -- 1. Cached Paint.with handle detached via `p.gradient = nil`
            local cached_keep = Paint.with({ color = 0xffff0000 })
            local cached_clear = Paint.with({ color = 0xffff0000 })
            cached_clear.gradient = nil

            -- 2. Explicit `gradient = false` in Paint.with must match Paint.new():copy(...)
            local t1 = { color = 0xff112233, gradient = false }
            local _w1 = Paint.with(t1)
            local _c1 = Paint.new():copy(t1)

            local t2 = {}
            t2.gradient = false
            t2.thickness = 2
            t2.color = 0xff445566
            local _w2 = Paint.with(t2)
            local _c2 = Paint.new():copy(t2)

            local _ = cached_keep
            "#,
        )
        .unwrap();

        let paints = paints.borrow();
        // Paint allocations:
        // [0] cached_keep (shared cached color 0xffff0000)
        // [1] cached_clear (CoW detached after `cached_clear.gradient = nil`)
        // [2] _w1, [3] Paint.new(), [4] _c1
        // [5] _w2, [6] Paint.new(), [7] _c2
        assert_eq!(paints.len(), 8);
        assert_eq!(
            *paints[0].0.borrow(),
            0xffff_0000,
            "resident cached paint must remain untouched"
        );
        assert_eq!(
            *paints[1].0.borrow(),
            0xff00_0000,
            "CoW detach for `p.gradient = nil` must invoke shader(None) and reset backend color"
        );
        assert_eq!(*paints[1].1.borrow(), 1);
        assert_eq!(
            *paints[2].0.borrow(),
            *paints[4].0.borrow(),
            "Paint.with(t1) must match Paint.new():copy(t1)"
        );
        assert_eq!(
            *paints[5].0.borrow(),
            *paints[7].0.borrow(),
            "Paint.with(t2) must match Paint.new():copy(t2)"
        );
    }
}
