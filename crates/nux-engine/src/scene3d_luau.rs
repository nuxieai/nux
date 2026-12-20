//! Safe pure-Rust `nuxie-luau-vm` bindings for `<scene3d>`.
//!
//! Exposes the full Spec §3 API (`Quat`, `Mat4`, `Color`, `Mesh3D`, `Entity3D`,
//! `InstanceBatch3D`, `Material3D`, `Camera3D`, `Light3D`, `AudioClip`,
//! `ModelAsset3D`, `Scene3D`, `PointerEvent`, `WheelEvent`) over the flat DOD
//! [`Scene3dWorld`] arena using shared frozen metatables (zero per-entity
//! closure allocation, zero `unsafe`, strict `is_finite` validation).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use nux_luau_vm::{Function, HostCtx, HostError, LuaString, MultiValue, Table, Value, Vm};
use nux_model3d::math::{self as model_math, Matrix};
use nux_model3d::primitive::{self, MAX_PROCEDURAL_INDICES, MAX_PROCEDURAL_VERTICES};
use nux_model3d::quat::{self, Quat};
use nux_model3d::spatial;
use nux_render_api::{ColorInt, SCENE3D_INSTANCE_STRIDE, ShaderUniformValue};

use super::{
    Batch3dHandle, CameraProjection, ColliderKind, Entity3dHandle, EntityAnimState,
    EntityGeometrySource, Light3dEntry, Light3dHandle, Light3dKind, Material3dHandle, Mesh3dHandle,
    Scene3dAudioCommand, Scene3dShadowMode, Scene3dWorld, ScriptEventPayload,
    color_int_to_linear_rgb, color_int_to_linear_rgba, color_int_to_rgba_f32,
};
use crate::id::{NodeIdx, VideoId};
use crate::model3d::{Model3dEnvironmentPreset, Model3dToneMapping};
use crate::script::{
    ScriptAssetRef, ScriptError, ScriptInputValue, ScriptPointerPhase, hardened_luau_limits,
};

/// Pre-interned Luau string keys shared across all Scene3D host callbacks in
/// one VM so per-frame handle checks and table reads/writes avoid re-interning
/// and temporary rooted `LuaString` allocations.
struct Scene3dKeys {
    kind: LuaString,
    slot: LuaString,
    gen_key: LuaString,
    entity: LuaString,
    mesh: LuaString,
    batch: LuaString,
    material: LuaString,
    x: LuaString,
    y: LuaString,
    z: LuaString,
    w: LuaString,
    r: LuaString,
    g: LuaString,
    b: LuaString,
    a: LuaString,
    origin: LuaString,
    dir: LuaString,
    depth: LuaString,
    visible: LuaString,
    min_key: LuaString,
    max_key: LuaString,
}

impl Scene3dKeys {
    fn new(vm: &mut Vm) -> Result<Self, ScriptError> {
        Ok(Self {
            kind: vm.create_string(b"_kind").map_err(vm_init_err)?,
            slot: vm.create_string(b"_slot").map_err(vm_init_err)?,
            gen_key: vm.create_string(b"_gen").map_err(vm_init_err)?,
            entity: vm.create_string(b"entity").map_err(vm_init_err)?,
            mesh: vm.create_string(b"mesh").map_err(vm_init_err)?,
            batch: vm.create_string(b"batch").map_err(vm_init_err)?,
            material: vm.create_string(b"material").map_err(vm_init_err)?,
            x: vm.create_string(b"x").map_err(vm_init_err)?,
            y: vm.create_string(b"y").map_err(vm_init_err)?,
            z: vm.create_string(b"z").map_err(vm_init_err)?,
            w: vm.create_string(b"w").map_err(vm_init_err)?,
            r: vm.create_string(b"r").map_err(vm_init_err)?,
            g: vm.create_string(b"g").map_err(vm_init_err)?,
            b: vm.create_string(b"b").map_err(vm_init_err)?,
            a: vm.create_string(b"a").map_err(vm_init_err)?,
            origin: vm.create_string(b"origin").map_err(vm_init_err)?,
            dir: vm.create_string(b"dir").map_err(vm_init_err)?,
            depth: vm.create_string(b"depth").map_err(vm_init_err)?,
            visible: vm.create_string(b"visible").map_err(vm_init_err)?,
            min_key: vm.create_string(b"min").map_err(vm_init_err)?,
            max_key: vm.create_string(b"max").map_err(vm_init_err)?,
        })
    }
}

/// Retained handle metatables installed once per `<scene3d>` VM.
#[derive(Clone)]
struct Scene3dMetatables {
    keys: Rc<Scene3dKeys>,
    quat_mt: Table,
    mat4_mt: Table,
    entity_mt: Table,
    mesh_mt: Table,
    batch_mt: Table,
    material_mt: Table,
    light_mt: Table,
    model_asset_mt: Table,
    image_asset_mt: Table,
    audio_mt: Table,
}

/// Live Luau VM state owned by one `<scene3d>` entry.
pub(super) struct Scene3dVmState {
    vm: Vm,
    step_counter: Rc<Cell<u64>>,
    step_budget: Rc<Cell<u64>>,
    self_table: Table,
    mts: Scene3dMetatables,
    update: Option<Function>,
    advance: Option<Function>,
    resize: Option<Function>,
    pointer_down: Option<Function>,
    pointer_move: Option<Function>,
    pointer_up: Option<Function>,
    pointer_cancel: Option<Function>,
    pointer_wheel: Option<Function>,
}

const RESERVED_CALLBACK_NAMES: &[&str] = &[
    "init",
    "update",
    "advance",
    "resize",
    "pointerDown",
    "pointerMove",
    "pointerUp",
    "pointerCancel",
    "pointerWheel",
    "scene",
];

#[cfg(test)]
thread_local! {
    static SCENE3D_VALIDATE_VM_BOOTS: Cell<usize> = const { Cell::new(0) };
    static SCENE3D_INSTANTIATE_VM_BOOTS: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_scene3d_vm_boot_counts() {
    SCENE3D_VALIDATE_VM_BOOTS.with(|c| c.set(0));
    SCENE3D_INSTANTIATE_VM_BOOTS.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn scene3d_vm_boot_counts() -> (usize, usize) {
    (
        SCENE3D_VALIDATE_VM_BOOTS.with(Cell::get),
        SCENE3D_INSTANTIATE_VM_BOOTS.with(Cell::get),
    )
}

/// Conservative upper bound on estimated `Vm::load` heap bytes for taking the
/// zero-VM validation fast path inside the 32 MiB hardened Luau VM (leaves 16 MiB
/// of headroom for VM startup/stdlib and falls back to an actual bounded
/// `Vm::load` check for oversized chunks or environment-dependent import keys).
const SAFE_ZERO_VM_LOAD_HEAP_BYTES: usize = crate::script::DEFAULT_SCRIPT_VM_MEMORY_BYTES / 2;

pub(super) fn load_heap_fits_hardened_vm_zero_boot(
    estimated_load_heap_bytes: usize,
    chunk_name_bytes: usize,
) -> bool {
    estimated_load_heap_bytes.saturating_add(chunk_name_bytes.saturating_add(40))
        <= SAFE_ZERO_VM_LOAD_HEAP_BYTES
}

pub(super) fn summary_fits_hardened_vm_zero_boot(
    summary: &nux_luau_vm::BytecodeModuleSummary,
    chunk_name_bytes: usize,
) -> bool {
    !summary.has_env_dependent_constants
        && load_heap_fits_hardened_vm_zero_boot(summary.estimated_load_heap_bytes, chunk_name_bytes)
}

impl Scene3dVmState {
    /// Returns `true` iff raw Luau `bytecode` passes structural bytecode validation
    /// within the hardened size and memory ceilings — avoiding a throwaway Luau VM
    /// whenever the static load-heap upper bound fits cleanly inside the hardened VM.
    pub(super) fn can_load_bytecode(bytecode: &[u8]) -> bool {
        let limits = hardened_luau_limits();
        if bytecode.is_empty() || bytecode.len() > limits.max_bytecode_bytes {
            return false;
        }
        let Ok(summary) = nux_luau_vm::validate_bytecode_summary(bytecode) else {
            return false;
        };
        if summary_fits_hardened_vm_zero_boot(&summary, b"validate".len()) {
            return true;
        }
        #[cfg(test)]
        SCENE3D_VALIDATE_VM_BOOTS.with(|c| c.set(c.get().saturating_add(1)));
        let Ok(mut vm) = Vm::with_limits(limits) else {
            return false;
        };
        vm.load(b"validate", bytecode).is_ok()
    }

    /// Returns `true` iff raw Luau `bytecode` executes cleanly at module scope inside a
    /// bounded Scene3D VM (with `Vec3`/`Quat`/`Mat4`/`Color`/`Mesh3D` globals
    /// installed) and returns either a factory function `function(scene)` or a
    /// Scene3D handler table (without a `<canvas>` `draw` method).
    pub(super) fn validate_module(name: &str, bytecode: &[u8]) -> bool {
        if bytecode.is_empty() || bytecode.len() > hardened_luau_limits().max_bytecode_bytes {
            return false;
        }
        let Ok(summary) = nux_luau_vm::validate_bytecode_summary(bytecode) else {
            return false;
        };
        // A validated module whose top-level main proto only constructs and returns
        // a zero-upvalue closure unconditionally evaluates to `Value::Function(_)`
        // with zero module-scope side effects — no throwaway probe VM is needed as
        // long as its estimated load heap fits cleanly inside the hardened VM and it
        // has no environment-dependent import table template keys.
        if summary.main_returns_pure_closure
            && summary_fits_hardened_vm_zero_boot(&summary, name.len())
        {
            return true;
        }
        #[cfg(test)]
        SCENE3D_VALIDATE_VM_BOOTS.with(|c| c.set(c.get().saturating_add(1)));
        let Ok(mut vm) = Vm::with_limits(hardened_luau_limits()) else {
            return false;
        };
        let step_counter = Rc::new(Cell::new(0u64));
        let budget = 250_000u64;
        {
            let counter = Rc::clone(&step_counter);
            vm.set_interrupt(move || {
                let next = counter.get().saturating_add(1);
                counter.set(next);
                if next > budget {
                    Err(HostError::from(nux_luau_vm::Error::Host(
                        "scene3d module validation step budget exceeded".to_owned(),
                    )))
                } else {
                    Ok(())
                }
            });
        }
        let dummy_registry = Rc::new(RefCell::new(super::Scene3dAssetRegistry::default()));
        let dummy_mesh_counter = Rc::new(Cell::new(1u64));
        let dummy_world = Rc::new(RefCell::new(Scene3dWorld::new(
            NodeIdx::NONE,
            dummy_registry,
            dummy_mesh_counter,
        )));
        let Ok(mts) = build_metatables(&mut vm, &dummy_world) else {
            return false;
        };
        if install_globals(&mut vm, &dummy_world, &mts).is_err() {
            return false;
        }
        let Ok(chunk) = vm.load(name.as_bytes(), bytecode) else {
            return false;
        };
        let Ok(top) = chunk.call::<_, Value>(&mut vm, ()) else {
            return false;
        };
        match top {
            Value::Function(_) => true,
            Value::Table(tbl) => {
                // Reject `<canvas>` handler tables that define `draw`.
                if get_optional_fn(&mut vm, &tbl, "draw").is_some() {
                    return false;
                }
                RESERVED_CALLBACK_NAMES
                    .iter()
                    .filter(|&&k| k != "scene")
                    .any(|k| get_optional_fn(&mut vm, &tbl, k).is_some())
            }
            _ => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn instantiate(
        name: &str,
        bytecode: &[u8],
        inputs: &HashMap<String, ScriptInputValue>,
        slot_videos: &HashMap<String, VideoId>,
        world: Rc<RefCell<Scene3dWorld>>,
        step_budget: Rc<Cell<u64>>,
        deterministic_seed: Option<u64>,
    ) -> Result<Self, ScriptError> {
        let mut limits = hardened_luau_limits();
        if let Some(seed) = deterministic_seed {
            limits.hash_seed = Some((seed, seed.rotate_left(32) ^ 0x9E37_79B9_7F4A_7C15));
            limits.clock_mode = nux_luau_vm::ClockMode::Fixed {
                unix_seconds: 1_700_000_000,
                clock_micros: 0,
            };
        }
        #[cfg(test)]
        SCENE3D_INSTANTIATE_VM_BOOTS.with(|c| c.set(c.get().saturating_add(1)));
        let mut vm = Vm::with_limits(limits).map_err(|e| ScriptError::VmInit(format!("{e:?}")))?;

        let step_counter = Rc::new(Cell::new(0u64));
        {
            let counter = Rc::clone(&step_counter);
            let budget = Rc::clone(&step_budget);
            vm.set_interrupt(move || {
                let next = counter.get().saturating_add(1);
                counter.set(next);
                if next > budget.get() {
                    Err(HostError::from(nux_luau_vm::Error::Host(
                        "scene3d script step budget exceeded".to_owned(),
                    )))
                } else {
                    Ok(())
                }
            });
        }

        if let Some(seed) = deterministic_seed {
            let globals = vm
                .globals()
                .map_err(|e| ScriptError::VmInit(format!("{e:?}")))?;
            if let Ok(math_tbl) = globals.get::<_, Table>(&mut vm, "math")
                && let Ok(seed_fn) = math_tbl.get::<_, Function>(&mut vm, "randomseed")
            {
                let _ = seed_fn.call::<_, ()>(&mut vm, seed as f64);
            }
        }

        let mts = build_metatables(&mut vm, &world)?;
        install_globals(&mut vm, &world, &mts)?;
        let camera_table = build_camera_table(&mut vm, &world, &mts)?;
        let scene_table = build_scene_table(&mut vm, &world, &mts, &camera_table)?;

        let map_err = |err: nux_luau_vm::Error| -> ScriptError {
            if step_counter.get() > step_budget.get() {
                ScriptError::BudgetExceeded
            } else {
                ScriptError::Runtime(format!("{err:?}"))
            }
        };

        reset_callback_state(&step_counter, &world);
        let chunk = vm
            .load(name.as_bytes(), bytecode)
            .map_err(|e| ScriptError::LoadFailed(format!("{e:?}")))?;
        let top: Value = chunk.call(&mut vm, ()).map_err(&map_err)?;
        let self_table: Table = match top {
            Value::Function(gen_fn) => gen_fn
                .call::<_, Table>(&mut vm, scene_table.clone())
                .map_err(&map_err)?,
            Value::Table(tbl) => tbl,
            _ => {
                return Err(ScriptError::Runtime(
                    "scene3d script must return a factory function `function(scene)` or handler table"
                        .to_owned(),
                ));
            }
        };

        // Extract lifecycle callbacks BEFORE writing inputs so no bound input
        // can ever clobber `init`/`update`/`advance`/pointer callbacks.
        let init = get_optional_fn(&mut vm, &self_table, "init");
        let update = get_optional_fn(&mut vm, &self_table, "update");
        let advance = get_optional_fn(&mut vm, &self_table, "advance");
        let resize = get_optional_fn(&mut vm, &self_table, "resize");
        let pointer_down = get_optional_fn(&mut vm, &self_table, "pointerDown");
        let pointer_move = get_optional_fn(&mut vm, &self_table, "pointerMove");
        let pointer_up = get_optional_fn(&mut vm, &self_table, "pointerUp");
        let pointer_cancel = get_optional_fn(&mut vm, &self_table, "pointerCancel");
        let pointer_wheel = get_optional_fn(&mut vm, &self_table, "pointerWheel");

        // Also expose `self.scene` if the script did not define a field named `scene`.
        if matches!(self_table.get::<_, Value>(&mut vm, "scene"), Ok(Value::Nil)) {
            let _ = self_table.set(&mut vm, "scene", scene_table);
        }

        for (k, v) in inputs {
            reset_callback_state(&step_counter, &world);
            write_input_into_table(&mut vm, &self_table, k, v, slot_videos, &world, &mts)
                .map_err(&map_err)?;
        }

        if let Some(init_fn) = init {
            reset_callback_state(&step_counter, &world);
            let _: Value = init_fn
                .call(&mut vm, self_table.clone())
                .map_err(&map_err)?;
        }

        Ok(Self {
            vm,
            step_counter,
            step_budget,
            self_table,
            mts,
            update,
            advance,
            resize,
            pointer_down,
            pointer_move,
            pointer_up,
            pointer_cancel,
            pointer_wheel,
        })
    }

    pub(super) fn has_advance(&self) -> bool {
        self.advance.is_some()
    }

    pub(super) fn has_resize(&self) -> bool {
        self.resize.is_some()
    }

    fn map_err(&self, err: nux_luau_vm::Error) -> ScriptError {
        if self.step_counter.get() > self.step_budget.get() {
            ScriptError::BudgetExceeded
        } else {
            ScriptError::Runtime(format!("{err:?}"))
        }
    }

    pub(super) fn write_input(
        &mut self,
        name: &str,
        value: &ScriptInputValue,
        slot_videos: &HashMap<String, VideoId>,
        world: &Rc<RefCell<Scene3dWorld>>,
    ) -> Result<(), ScriptError> {
        reset_callback_state(&self.step_counter, world);
        write_input_into_table(
            &mut self.vm,
            &self.self_table,
            name,
            value,
            slot_videos,
            world,
            &self.mts,
        )
        .map_err(|e| self.map_err(e))
    }

    pub(super) fn clear_input(
        &mut self,
        name: &str,
        world: &Rc<RefCell<Scene3dWorld>>,
    ) -> Result<(), ScriptError> {
        if name.is_empty() || RESERVED_CALLBACK_NAMES.contains(&name) {
            return Ok(());
        }
        reset_callback_state(&self.step_counter, world);
        self.self_table
            .set(&mut self.vm, name, Value::Nil)
            .map_err(|e| self.map_err(e))
    }

    pub(super) fn call_update(
        &mut self,
        world: &Rc<RefCell<Scene3dWorld>>,
    ) -> Result<(), ScriptError> {
        let Some(f) = self.update.clone() else {
            return Ok(());
        };
        reset_callback_state(&self.step_counter, world);
        let _: Value = f
            .call_one(&mut self.vm, &[Value::Table(self.self_table.clone())])
            .map_err(|e| self.map_err(e))?;
        Ok(())
    }

    pub(super) fn call_advance(
        &mut self,
        dt: f32,
        world: &Rc<RefCell<Scene3dWorld>>,
    ) -> Result<bool, ScriptError> {
        let Some(f) = self.advance.clone() else {
            return Ok(false);
        };
        reset_callback_state(&self.step_counter, world);
        let val: Value = f
            .call_one(
                &mut self.vm,
                &[
                    Value::Table(self.self_table.clone()),
                    Value::Number(f64::from(dt)),
                ],
            )
            .map_err(|e| self.map_err(e))?;
        Ok(match val {
            Value::Boolean(b) => b,
            Value::Nil => false,
            _ => true,
        })
    }

    pub(super) fn call_resize(
        &mut self,
        width: f32,
        height: f32,
        world: &Rc<RefCell<Scene3dWorld>>,
    ) -> Result<(), ScriptError> {
        let Some(f) = self.resize.clone() else {
            return Ok(());
        };
        reset_callback_state(&self.step_counter, world);
        let _: Value = f
            .call_one(
                &mut self.vm,
                &[
                    Value::Table(self.self_table.clone()),
                    Value::Number(f64::from(width)),
                    Value::Number(f64::from(height)),
                ],
            )
            .map_err(|e| self.map_err(e))?;
        Ok(())
    }

    /// Invoke the matching pointer callback if present. Returns `(invoked, consumed)`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn call_pointer(
        &mut self,
        phase: ScriptPointerPhase,
        pointer_id: i32,
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        world: &Rc<RefCell<Scene3dWorld>>,
    ) -> Result<(bool, bool), ScriptError> {
        let f = match phase {
            ScriptPointerPhase::Down => self.pointer_down.clone(),
            ScriptPointerPhase::Move => self.pointer_move.clone(),
            ScriptPointerPhase::Up => self.pointer_up.clone(),
            ScriptPointerPhase::Cancel => self.pointer_cancel.clone(),
        };
        let Some(f) = f else {
            return Ok((false, false));
        };
        reset_callback_state(&self.step_counter, world);
        let consumed = Rc::new(Cell::new(false));
        let ev = build_pointer_event_table(&mut self.vm, pointer_id, x, y, dx, dy, &consumed)
            .map_err(|e| self.map_err(e))?;
        let ret: Value = f
            .call_one(
                &mut self.vm,
                &[Value::Table(self.self_table.clone()), Value::Table(ev)],
            )
            .map_err(|e| self.map_err(e))?;
        Ok((true, consumed.get() || matches!(ret, Value::Boolean(true))))
    }

    /// Invoke `pointerWheel` if present. Returns `(invoked, consumed)`.
    pub(super) fn call_wheel(
        &mut self,
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        world: &Rc<RefCell<Scene3dWorld>>,
    ) -> Result<(bool, bool), ScriptError> {
        let Some(f) = self.pointer_wheel.clone() else {
            return Ok((false, false));
        };
        reset_callback_state(&self.step_counter, world);
        let consumed = Rc::new(Cell::new(false));
        let ev = build_pointer_event_table(&mut self.vm, 0, x, y, dx, dy, &consumed)
            .map_err(|e| self.map_err(e))?;
        let ret: Value = f
            .call_one(
                &mut self.vm,
                &[Value::Table(self.self_table.clone()), Value::Table(ev)],
            )
            .map_err(|e| self.map_err(e))?;
        Ok((true, consumed.get() || matches!(ret, Value::Boolean(true))))
    }

    pub(super) fn call_trigger(
        &mut self,
        name: &str,
        world: &Rc<RefCell<Scene3dWorld>>,
    ) -> Result<(), ScriptError> {
        if name.is_empty() || RESERVED_CALLBACK_NAMES.contains(&name) {
            return Ok(());
        }
        let Some(f) = get_optional_fn(&mut self.vm, &self.self_table, name) else {
            return Ok(());
        };
        reset_callback_state(&self.step_counter, world);
        let _: Value = f
            .call_one(&mut self.vm, &[Value::Table(self.self_table.clone())])
            .map_err(|e| self.map_err(e))?;
        Ok(())
    }
}

fn reset_callback_state(counter: &Cell<u64>, world: &Rc<RefCell<Scene3dWorld>>) {
    counter.set(0);
    let mut w = world.borrow_mut();
    w.emits_this_callback = 0;
    w.audio_this_callback = 0;
}

fn host_err(msg: impl Into<String>) -> HostError {
    HostError::from(nux_luau_vm::Error::Host(msg.into()))
}

fn vm_init_err(e: nux_luau_vm::Error) -> ScriptError {
    ScriptError::VmInit(format!("{e:?}"))
}

fn get_optional_fn(vm: &mut Vm, tbl: &Table, key: &str) -> Option<Function> {
    match tbl.get_field::<Value>(vm, key) {
        Ok(Value::Function(f)) => Some(f),
        _ => None,
    }
}

fn build_pointer_event_table(
    vm: &mut Vm,
    pointer_id: i32,
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    consumed: &Rc<Cell<bool>>,
) -> Result<Table, nux_luau_vm::Error> {
    let ev = vm.create_table()?;
    ev.set(vm, "id", f64::from(pointer_id))?;
    ev.set(vm, "x", f64::from(x))?;
    ev.set(vm, "y", f64::from(y))?;
    ev.set(vm, "dx", f64::from(dx))?;
    ev.set(vm, "dy", f64::from(dy))?;
    let flag = Rc::clone(consumed);
    let consume_fn = vm.create_function("PointerEvent.consume", move |_ctx, _: MultiValue| {
        flag.set(true);
        Ok(())
    })?;
    ev.set(vm, "consume", consume_fn)?;
    Ok(ev)
}

fn write_input_into_table(
    vm: &mut Vm,
    self_table: &Table,
    name: &str,
    value: &ScriptInputValue,
    slot_videos: &HashMap<String, VideoId>,
    world: &Rc<RefCell<Scene3dWorld>>,
    mts: &Scene3dMetatables,
) -> Result<(), nux_luau_vm::Error> {
    if RESERVED_CALLBACK_NAMES.contains(&name) {
        return Ok(());
    }
    if !matches!(value, ScriptInputValue::Video(_)) {
        world.borrow_mut().clear_video_input(name);
    }
    if !matches!(value, ScriptInputValue::Material3d(_)) {
        let old_handle = world.borrow_mut().input_owned_materials.remove(name);
        if let Some(old_h) = old_handle {
            world.borrow_mut().destroy_material(old_h);
        }
    }
    match value {
        ScriptInputValue::Number(v) => self_table.set(vm, name, *v),
        ScriptInputValue::Bool(b) => self_table.set(vm, name, *b),
        ScriptInputValue::String(s) => self_table.set(vm, name, s.as_str()),
        ScriptInputValue::Color(c) => self_table.set(vm, name, f64::from(*c)),
        ScriptInputValue::Model3d(Some(asset_ref)) => {
            let aid = {
                let w = world.borrow();
                let reg = w.registry.borrow();
                reg.resolve_model(asset_ref)
            };
            if let Some(asset_id) = aid {
                let label = asset_ref.display_label();
                let h = make_model_asset_table(vm, asset_id, &label, &mts.model_asset_mt)?;
                self_table.set(vm, name, h)
            } else {
                // Record unresolved bound model only during initialization so late
                // arrival via `sync_model_asset` can recover without leaking memory.
                let mut w = world.borrow_mut();
                w.record_missing_model(asset_ref);
                drop(w);
                self_table.set(vm, name, Value::Nil)
            }
        }
        ScriptInputValue::Model3d(None) => self_table.set(vm, name, Value::Nil),
        ScriptInputValue::Material3d(opt_ref) => {
            // Reclaim any previous input-owned material instance for this field so
            // repeated material input swaps do not exhaust MAX_SCENE3D_MATERIALS.
            let old_handle = world.borrow_mut().input_owned_materials.remove(name);
            if let Some(old_h) = old_handle {
                world.borrow_mut().destroy_material(old_h);
            }
            if let Some(asset_ref) = opt_ref {
                let res = world.borrow_mut().create_material(asset_ref);
                match res {
                    Ok(mh) => {
                        let res = make_material_handle_table(vm, mh, &mts.material_mt)
                            .and_then(|h| self_table.set(vm, name, h));
                        match res {
                            Ok(()) => {
                                world
                                    .borrow_mut()
                                    .input_owned_materials
                                    .insert(name.to_owned(), mh);
                                Ok(())
                            }
                            Err(err) => {
                                world.borrow_mut().destroy_material(mh);
                                Err(err)
                            }
                        }
                    }
                    Err(_) => self_table.set(vm, name, Value::Nil),
                }
            } else {
                self_table.set(vm, name, Value::Nil)
            }
        }
        ScriptInputValue::Image(Some(asset_ref)) => {
            let label = asset_ref.display_label();
            let h = make_image_asset_table(
                vm,
                "image",
                Some(asset_ref),
                &label,
                None,
                &mts.image_asset_mt,
            )?;
            self_table.set(vm, name, h)
        }
        ScriptInputValue::Image(None) => self_table.set(vm, name, Value::Nil),
        ScriptInputValue::Video(Some(asset_ref)) => {
            let vid_binding =
                if let Some(vid) = slot_videos.get(name).copied().filter(|v| v.is_some()) {
                    let token = world.borrow_mut().bind_video_input(name, vid);
                    Some((vid, token))
                } else {
                    world.borrow_mut().clear_video_input(name);
                    None
                };
            let label = asset_ref.display_label();
            let h = make_image_asset_table(
                vm,
                "video",
                Some(asset_ref),
                &label,
                vid_binding,
                &mts.image_asset_mt,
            )?;
            self_table.set(vm, name, h)
        }
        ScriptInputValue::Video(None) => {
            world.borrow_mut().clear_video_input(name);
            self_table.set(vm, name, Value::Nil)
        }
        ScriptInputValue::Artboard(_) | ScriptInputValue::Trigger(_) => Ok(()),
    }
}

// =========================================================================
// Value extraction / sanitization helpers (zero panics, strict is_finite)
// =========================================================================

fn finite_f32(v: f64) -> Option<f32> {
    let f = v as f32;
    f.is_finite().then_some(f)
}

fn val_f32(v: Option<&Value>) -> Option<f32> {
    match v {
        Some(Value::Number(n)) => finite_f32(*n),
        Some(Value::Integer(i)) => finite_f32(*i as f64),
        _ => None,
    }
}

fn val_f64(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) if n.is_finite() => Some(*n),
        Some(Value::Integer(i)) => Some(*i as f64),
        _ => None,
    }
}

fn val_bool(v: Option<&Value>) -> Option<bool> {
    match v {
        Some(Value::Boolean(b)) => Some(*b),
        _ => None,
    }
}

fn val_string(vm: &mut Vm, v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => s.to_str(vm).ok(),
        _ => None,
    }
}

fn extract_vec3(vm: &mut Vm, v: &Value) -> Option<[f32; 3]> {
    match v {
        Value::Vector(arr) => {
            if arr.iter().all(|c| c.is_finite()) {
                Some(*arr)
            } else {
                None
            }
        }
        Value::Table(t) => {
            let read_comp =
                |vm: &mut Vm, named: &str, idx: i64, default: Option<f32>| -> Option<f32> {
                    match t.get::<_, Value>(vm, named).ok() {
                        Some(v) if !matches!(v, Value::Nil) => val_f32(Some(&v)),
                        _ => match t.get::<_, Value>(vm, idx).ok() {
                            Some(v) if !matches!(v, Value::Nil) => val_f32(Some(&v)),
                            _ => default,
                        },
                    }
                };
            let x = read_comp(vm, "x", 1, None)?;
            let y = read_comp(vm, "y", 2, None)?;
            let z = read_comp(vm, "z", 3, Some(0.0))?;
            Some([x, y, z])
        }
        _ => None,
    }
}

fn parse_opt_non_neg_f32(v: Option<&Value>, default: f32) -> Option<f32> {
    match v {
        None | Some(Value::Nil) => Some(default),
        Some(other) => val_f32(Some(other)).filter(|&d| d >= 0.0),
    }
}

fn parse_opt_mask(v: Option<&Value>) -> Option<u32> {
    match v {
        None | Some(Value::Nil) => Some(u32::MAX),
        Some(Value::Integer(i)) => u32::try_from(*i).ok(),
        Some(Value::Number(n))
            if n.is_finite() && *n >= 0.0 && *n <= f64::from(u32::MAX) && n.fract() == 0.0 =>
        {
            Some(*n as u32)
        }
        _ => None,
    }
}

fn extract_scale(vm: &mut Vm, v: &Value) -> Option<[f32; 3]> {
    match v {
        Value::Number(n) => finite_f32(*n).map(|s| [s, s, s]),
        Value::Integer(i) => finite_f32(*i as f64).map(|s| [s, s, s]),
        _ => extract_vec3(vm, v),
    }
}

fn extract_quat(vm: &mut Vm, v: &Value) -> Option<Quat> {
    let Value::Table(t) = v else {
        return None;
    };
    let x = t.get::<_, f64>(vm, "x").ok().and_then(finite_f32)?;
    let y = t.get::<_, f64>(vm, "y").ok().and_then(finite_f32)?;
    let z = t.get::<_, f64>(vm, "z").ok().and_then(finite_f32)?;
    let w = t.get::<_, f64>(vm, "w").ok().and_then(finite_f32)?;
    Some(quat::normalize([x, y, z, w]))
}

fn extract_mat4(vm: &mut Vm, v: &Value) -> Option<Matrix> {
    let Value::Table(t) = v else {
        return None;
    };
    let mut m = [0.0f32; 16];
    for i in 0..16 {
        let f = t
            .get::<_, f64>(vm, (i + 1) as i64)
            .ok()
            .and_then(finite_f32)?;
        m[i] = f;
    }
    Some(m)
}

/// Extracts RGBA in `0..1` (sRGB color space for tint / clear / uniform).
fn extract_color_rgba(vm: &mut Vm, v: &Value) -> Option<[f32; 4]> {
    match v {
        Value::Number(n) if n.is_finite() => {
            let c = (*n as i64) as u32;
            Some(color_int_to_rgba_f32(c))
        }
        Value::Integer(i) => Some(color_int_to_rgba_f32(*i as u32)),
        Value::Vector(arr) if arr.iter().all(|c| c.is_finite()) => {
            Some([arr[0], arr[1], arr[2], 1.0])
        }
        Value::Table(t) => {
            let r = t
                .get::<_, f64>(vm, "r")
                .ok()
                .and_then(finite_f32)
                .or_else(|| t.get::<_, f64>(vm, "x").ok().and_then(finite_f32))
                .or_else(|| t.get::<_, f64>(vm, 1).ok().and_then(finite_f32))?;
            let g = t
                .get::<_, f64>(vm, "g")
                .ok()
                .and_then(finite_f32)
                .or_else(|| t.get::<_, f64>(vm, "y").ok().and_then(finite_f32))
                .or_else(|| t.get::<_, f64>(vm, 2).ok().and_then(finite_f32))?;
            let b = t
                .get::<_, f64>(vm, "b")
                .ok()
                .and_then(finite_f32)
                .or_else(|| t.get::<_, f64>(vm, "z").ok().and_then(finite_f32))
                .or_else(|| t.get::<_, f64>(vm, 3).ok().and_then(finite_f32))?;
            let a = t
                .get::<_, f64>(vm, "a")
                .ok()
                .and_then(finite_f32)
                .or_else(|| t.get::<_, f64>(vm, "w").ok().and_then(finite_f32))
                .or_else(|| t.get::<_, f64>(vm, 4).ok().and_then(finite_f32))
                .unwrap_or(1.0);
            Some([r, g, b, a])
        }
        _ => None,
    }
}

fn extract_color_linear_rgba(vm: &mut Vm, v: &Value) -> Option<[f32; 4]> {
    match v {
        Value::Number(n) if n.is_finite() => {
            let c = (*n as i64) as u32;
            Some(color_int_to_linear_rgba(c))
        }
        Value::Integer(i) => Some(color_int_to_linear_rgba(*i as u32)),
        _ => extract_color_rgba(vm, v),
    }
}

fn extract_color_linear_rgb(vm: &mut Vm, v: &Value) -> Option<[f32; 3]> {
    match v {
        Value::Number(n) if n.is_finite() => {
            let c = (*n as i64) as u32;
            Some(color_int_to_linear_rgb(c))
        }
        Value::Integer(i) => Some(color_int_to_linear_rgb(*i as u32)),
        _ => extract_color_rgba(vm, v).map(|c| [c[0], c[1], c[2]]),
    }
}

fn arg_f32(ctx: &HostCtx<'_>, i: isize) -> Option<f32> {
    ctx.arg_f64(i).and_then(finite_f32)
}

fn arg_f64_finite(ctx: &HostCtx<'_>, i: isize) -> Option<f64> {
    ctx.arg_f64(i).filter(|n| n.is_finite())
}

fn read_handle_arg(
    ctx: &mut HostCtx<'_>,
    i: isize,
    keys: &Scene3dKeys,
    expected: &LuaString,
    expected_str: &str,
) -> Option<(u32, u32)> {
    if ctx.table_raw_field_equals(i, &keys.kind, expected)
        && let (Some(slot), Some(gen_val)) = (
            ctx.table_raw_field_number(i, &keys.slot),
            ctx.table_raw_field_number(i, &keys.gen_key),
        )
    {
        return Some((slot as u32, gen_val as u32));
    }
    if !ctx.arg_is_table(i) {
        return None;
    }
    let v = ctx.value(i).ok()?;
    let Value::Table(t) = v else { return None };
    if t.get::<_, Option<String>>(ctx, "_kind")
        .ok()
        .flatten()
        .as_deref()
        != Some(expected_str)
    {
        return None;
    }
    let slot = t.get::<_, f64>(ctx, "_slot").ok()? as u32;
    let generation = t.get::<_, f64>(ctx, "_gen").ok()? as u32;
    Some((slot, generation))
}

fn read_entity_handle_arg(
    ctx: &mut HostCtx<'_>,
    i: isize,
    keys: &Scene3dKeys,
) -> Option<Entity3dHandle> {
    let (slot, generation) = read_handle_arg(ctx, i, keys, &keys.entity, "entity")?;
    Some(Entity3dHandle { slot, generation })
}

fn read_mesh_handle_arg(
    ctx: &mut HostCtx<'_>,
    i: isize,
    keys: &Scene3dKeys,
) -> Option<Mesh3dHandle> {
    let (slot, generation) = read_handle_arg(ctx, i, keys, &keys.mesh, "mesh")?;
    Some(Mesh3dHandle { slot, generation })
}

fn read_batch_handle_arg(
    ctx: &mut HostCtx<'_>,
    i: isize,
    keys: &Scene3dKeys,
) -> Option<Batch3dHandle> {
    let (slot, generation) = read_handle_arg(ctx, i, keys, &keys.batch, "batch")?;
    Some(Batch3dHandle { slot, generation })
}

fn read_material_handle_arg(
    ctx: &mut HostCtx<'_>,
    i: isize,
    keys: &Scene3dKeys,
) -> Option<Material3dHandle> {
    let (slot, generation) = read_handle_arg(ctx, i, keys, &keys.material, "material")?;
    Some(Material3dHandle { slot, generation })
}

fn extract_vec3_arg_raw(ctx: &HostCtx<'_>, i: isize, keys: &Scene3dKeys) -> Option<[f32; 3]> {
    if let Some(arr) = ctx.arg_vector(i) {
        return arr.iter().all(|c| c.is_finite()).then_some(arr);
    }
    if ctx.arg_is_table(i) && !ctx.arg_table_has_metatable(i) {
        let read_comp = |key: &LuaString, idx: i64, default: Option<f32>| -> Option<f32> {
            match ctx.table_raw_field_number_or_nil(i, key) {
                Some(Some(n)) => finite_f32(n),
                None => None,
                Some(None) => match ctx.table_raw_index_number_or_nil(i, idx) {
                    Some(Some(n)) => finite_f32(n),
                    None => None,
                    Some(None) => default,
                },
            }
        };
        let x = read_comp(&keys.x, 1, None)?;
        let y = read_comp(&keys.y, 2, None)?;
        let z = read_comp(&keys.z, 3, Some(0.0))?;
        return Some([x, y, z]);
    }
    None
}

fn extract_vec3_arg(ctx: &mut HostCtx<'_>, i: isize, keys: &Scene3dKeys) -> Option<[f32; 3]> {
    if let Some(v) = extract_vec3_arg_raw(ctx, i, keys) {
        return Some(v);
    }
    if !ctx.arg_table_has_metatable(i) {
        return None;
    }
    let val = ctx.value(i).ok()?;
    extract_vec3(ctx, &val)
}

fn extract_scale_arg(ctx: &mut HostCtx<'_>, i: isize, keys: &Scene3dKeys) -> Option<[f32; 3]> {
    if let Some(s) = arg_f32(ctx, i) {
        return Some([s, s, s]);
    }
    extract_vec3_arg(ctx, i, keys)
}

fn extract_quat_arg(ctx: &mut HostCtx<'_>, i: isize, keys: &Scene3dKeys) -> Option<Quat> {
    if let (Some(x), Some(y), Some(z), Some(w)) = (
        ctx.table_raw_field_number(i, &keys.x).and_then(finite_f32),
        ctx.table_raw_field_number(i, &keys.y).and_then(finite_f32),
        ctx.table_raw_field_number(i, &keys.z).and_then(finite_f32),
        ctx.table_raw_field_number(i, &keys.w).and_then(finite_f32),
    ) {
        return Some(quat::normalize([x, y, z, w]));
    }
    if !ctx.arg_is_table(i) {
        return None;
    }
    let val = ctx.value(i).ok()?;
    extract_quat(ctx, &val)
}

fn extract_mat4_arg(ctx: &mut HostCtx<'_>, i: isize) -> Option<Matrix> {
    if ctx.arg_is_table(i) {
        let mut m = [0.0f32; 16];
        let mut ok = true;
        for (idx, slot) in m.iter_mut().enumerate() {
            if let Some(f) = ctx
                .table_raw_index_number(i, idx.saturating_add(1) as i64)
                .and_then(finite_f32)
            {
                *slot = f;
            } else {
                ok = false;
                break;
            }
        }
        if ok {
            return Some(m);
        }
    }
    if !ctx.arg_is_table(i) {
        return None;
    }
    let val = ctx.value(i).ok()?;
    extract_mat4(ctx, &val)
}

fn extract_color_rgba_arg_raw(ctx: &HostCtx<'_>, i: isize, keys: &Scene3dKeys) -> Option<[f32; 4]> {
    if let Some(int_v) = ctx.arg_i64(i) {
        return Some(color_int_to_rgba_f32(int_v as u32));
    }
    if let Some(n) = ctx.arg_f64(i) {
        if n.is_finite() {
            return Some(color_int_to_rgba_f32((n as i64) as u32));
        }
        return None;
    }
    if let Some(arr) = ctx.arg_vector(i) {
        return arr
            .iter()
            .all(|c| c.is_finite())
            .then_some([arr[0], arr[1], arr[2], 1.0]);
    }
    if ctx.arg_is_table(i) && !ctx.arg_table_has_metatable(i) {
        // Validate each alias for finiteness before falling through, and bail
        // out to `extract_color_rgba` on any present non-number (e.g. a numeric
        // string like `"0.5"`).
        let read_chan =
            |k1: &LuaString, k2: &LuaString, idx: i64, default: Option<f32>| -> Option<f32> {
                match ctx.table_raw_field_number_or_nil(i, k1) {
                    Some(Some(n)) => {
                        if let Some(f) = finite_f32(n) {
                            return Some(f);
                        }
                    }
                    Some(None) => {}
                    None => return None,
                }
                match ctx.table_raw_field_number_or_nil(i, k2) {
                    Some(Some(n)) => {
                        if let Some(f) = finite_f32(n) {
                            return Some(f);
                        }
                    }
                    Some(None) => {}
                    None => return None,
                }
                match ctx.table_raw_index_number_or_nil(i, idx) {
                    Some(Some(n)) => {
                        if let Some(f) = finite_f32(n) {
                            return Some(f);
                        }
                    }
                    Some(None) => {}
                    None => return None,
                }
                default
            };
        let r = read_chan(&keys.r, &keys.x, 1, None)?;
        let g = read_chan(&keys.g, &keys.y, 2, None)?;
        let b = read_chan(&keys.b, &keys.z, 3, None)?;
        let a = read_chan(&keys.a, &keys.w, 4, Some(1.0))?;
        return Some([r, g, b, a]);
    }
    None
}

fn extract_color_rgba_arg(ctx: &mut HostCtx<'_>, i: isize, keys: &Scene3dKeys) -> Option<[f32; 4]> {
    if let Some(c) = extract_color_rgba_arg_raw(ctx, i, keys) {
        return Some(c);
    }
    if !ctx.arg_is_table(i) {
        return None;
    }
    let val = ctx.value(i).ok()?;
    extract_color_rgba(ctx, &val)
}

fn extract_color_linear_rgba_arg(
    ctx: &mut HostCtx<'_>,
    i: isize,
    keys: &Scene3dKeys,
) -> Option<[f32; 4]> {
    if let Some(int_v) = ctx.arg_i64(i) {
        return Some(color_int_to_linear_rgba(int_v as u32));
    }
    if let Some(n) = ctx.arg_f64(i) {
        if n.is_finite() {
            return Some(color_int_to_linear_rgba((n as i64) as u32));
        }
        return None;
    }
    extract_color_rgba_arg(ctx, i, keys)
}

fn push_quat(
    ctx: &mut HostCtx<'_>,
    q: Quat,
    keys: &Scene3dKeys,
    mt: &Table,
) -> Result<(), HostError> {
    ctx.push_table_fields(
        &[
            (&keys.x, Value::Number(f64::from(q[0]))),
            (&keys.y, Value::Number(f64::from(q[1]))),
            (&keys.z, Value::Number(f64::from(q[2]))),
            (&keys.w, Value::Number(f64::from(q[3]))),
        ],
        Some(mt),
    )
}

fn push_mat4(ctx: &mut HostCtx<'_>, m: Matrix, mt: &Table) -> Result<(), HostError> {
    let vals = m.map(f64::from);
    ctx.push_table_array_f64(&vals, Some(mt))
}

fn push_bounds(
    ctx: &mut HostCtx<'_>,
    min_v: [f32; 3],
    max_v: [f32; 3],
    keys: &Scene3dKeys,
) -> Result<(), HostError> {
    ctx.push_table_fields(
        &[
            (&keys.min_key, Value::Vector(min_v)),
            (&keys.max_key, Value::Vector(max_v)),
        ],
        None,
    )
}

fn extract_vec3_list_bytes(bytes: &[u8], max_elements: usize) -> Result<Vec<[f32; 3]>, HostError> {
    let byte_len = bytes.len();
    if byte_len % 12 != 0 {
        return Err(host_err(
            "position/normal buffer byte length must be a multiple of 12 (f32x3)",
        ));
    }
    let count = byte_len / 12;
    if count > max_elements {
        return Err(host_err(format!(
            "vertex count {count} exceeds limit ({max_elements})"
        )));
    }
    let mut out = Vec::with_capacity(count);
    for chunk in bytes.chunks_exact(12) {
        let x = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        let y = f32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        let z = f32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]);
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return Err(host_err("buffer contains non-finite vec3 component"));
        }
        out.push([x, y, z]);
    }
    Ok(out)
}

fn make_entity_handle_table(
    vm: &mut Vm,
    h: Entity3dHandle,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    let t = vm.create_table()?;
    t.set(vm, "_kind", "entity")?;
    t.set(vm, "_slot", f64::from(h.slot))?;
    t.set(vm, "_gen", f64::from(h.generation))?;
    t.set_metatable(vm, Some(mt))?;
    Ok(t)
}

fn make_mesh_handle_table(
    vm: &mut Vm,
    h: Mesh3dHandle,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    let t = vm.create_table()?;
    t.set(vm, "_kind", "mesh")?;
    t.set(vm, "_slot", f64::from(h.slot))?;
    t.set(vm, "_gen", f64::from(h.generation))?;
    t.set_metatable(vm, Some(mt))?;
    Ok(t)
}

fn make_batch_handle_table(
    vm: &mut Vm,
    h: Batch3dHandle,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    let t = vm.create_table()?;
    t.set(vm, "_kind", "batch")?;
    t.set(vm, "_slot", f64::from(h.slot))?;
    t.set(vm, "_gen", f64::from(h.generation))?;
    t.set_metatable(vm, Some(mt))?;
    Ok(t)
}

fn make_material_handle_table(
    vm: &mut Vm,
    h: Material3dHandle,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    let t = vm.create_table()?;
    t.set(vm, "_kind", "material")?;
    t.set(vm, "_slot", f64::from(h.slot))?;
    t.set(vm, "_gen", f64::from(h.generation))?;
    t.set_metatable(vm, Some(mt))?;
    Ok(t)
}

fn make_light_handle_table(
    vm: &mut Vm,
    h: Light3dHandle,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    let t = vm.create_table()?;
    t.set(vm, "_kind", "light")?;
    t.set(vm, "_slot", f64::from(h.slot))?;
    t.set(vm, "_gen", f64::from(h.generation))?;
    t.set_metatable(vm, Some(mt))?;
    Ok(t)
}

fn make_model_asset_table(
    vm: &mut Vm,
    asset_id: u32,
    path: &str,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    let t = vm.create_table()?;
    t.set(vm, "_kind", "model")?;
    t.set(vm, "_asset_id", f64::from(asset_id))?;
    t.set(vm, "_path", path)?;
    t.set_metatable(vm, Some(mt))?;
    Ok(t)
}

fn make_image_asset_table(
    vm: &mut Vm,
    kind: &str,
    asset_ref: Option<&ScriptAssetRef>,
    path: &str,
    video_binding: Option<(VideoId, u64)>,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    let t = vm.create_table()?;
    t.set(vm, "_kind", kind)?;
    t.set(vm, "_path", path)?;
    if let Some(ScriptAssetRef::Id(aid)) = asset_ref {
        t.set(vm, "_asset_id", f64::from(*aid))?;
    }
    if let Some((vid, token)) = video_binding
        && vid.is_some()
    {
        t.set(vm, "_video_id", f64::from(vid.0))?;
        t.set(vm, "_video_token", token as f64)?;
    }
    t.set_metatable(vm, Some(mt))?;
    Ok(t)
}

fn make_audio_clip_table(vm: &mut Vm, path: &str, mt: &Table) -> Result<Table, nux_luau_vm::Error> {
    let t = vm.create_table()?;
    t.set(vm, "_kind", "audio")?;
    t.set(vm, "_path", path)?;
    t.set_metatable(vm, Some(mt))?;
    Ok(t)
}

fn read_entity_handle(vm: &mut Vm, v: &Value) -> Option<Entity3dHandle> {
    let Value::Table(t) = v else { return None };
    if t.get::<_, Option<String>>(vm, "_kind")
        .ok()
        .flatten()
        .as_deref()
        != Some("entity")
    {
        return None;
    }
    let slot = t.get::<_, f64>(vm, "_slot").ok()? as u32;
    let generation = t.get::<_, f64>(vm, "_gen").ok()? as u32;
    Some(Entity3dHandle { slot, generation })
}

fn read_mesh_handle(vm: &mut Vm, v: &Value) -> Option<Mesh3dHandle> {
    let Value::Table(t) = v else { return None };
    if t.get::<_, Option<String>>(vm, "_kind")
        .ok()
        .flatten()
        .as_deref()
        != Some("mesh")
    {
        return None;
    }
    let slot = t.get::<_, f64>(vm, "_slot").ok()? as u32;
    let generation = t.get::<_, f64>(vm, "_gen").ok()? as u32;
    Some(Mesh3dHandle { slot, generation })
}

fn read_batch_handle(vm: &mut Vm, v: &Value) -> Option<Batch3dHandle> {
    let Value::Table(t) = v else { return None };
    if t.get::<_, Option<String>>(vm, "_kind")
        .ok()
        .flatten()
        .as_deref()
        != Some("batch")
    {
        return None;
    }
    let slot = t.get::<_, f64>(vm, "_slot").ok()? as u32;
    let generation = t.get::<_, f64>(vm, "_gen").ok()? as u32;
    Some(Batch3dHandle { slot, generation })
}

fn read_material_handle(vm: &mut Vm, v: &Value) -> Option<Material3dHandle> {
    let Value::Table(t) = v else { return None };
    if t.get::<_, Option<String>>(vm, "_kind")
        .ok()
        .flatten()
        .as_deref()
        != Some("material")
    {
        return None;
    }
    let slot = t.get::<_, f64>(vm, "_slot").ok()? as u32;
    let generation = t.get::<_, f64>(vm, "_gen").ok()? as u32;
    Some(Material3dHandle { slot, generation })
}

fn read_light_handle(vm: &mut Vm, v: &Value) -> Option<Light3dHandle> {
    let Value::Table(t) = v else { return None };
    if t.get::<_, Option<String>>(vm, "_kind")
        .ok()
        .flatten()
        .as_deref()
        != Some("light")
    {
        return None;
    }
    let slot = t.get::<_, f64>(vm, "_slot").ok()? as u32;
    let generation = t.get::<_, f64>(vm, "_gen").ok()? as u32;
    Some(Light3dHandle { slot, generation })
}

fn read_geometry_source(vm: &mut Vm, v: Option<&Value>, normalize: bool) -> EntityGeometrySource {
    let Some(Value::Table(t)) = v else {
        return EntityGeometrySource::Empty;
    };
    let kind = t.get::<_, Option<String>>(vm, "_kind").ok().flatten();
    match kind.as_deref() {
        Some("model") => {
            if let Ok(aid) = t.get::<_, f64>(vm, "_asset_id") {
                EntityGeometrySource::Model {
                    asset_id: aid as u32,
                    normalize,
                }
            } else {
                EntityGeometrySource::Empty
            }
        }
        Some("mesh") => {
            if let (Ok(slot), Ok(generation)) =
                (t.get::<_, f64>(vm, "_slot"), t.get::<_, f64>(vm, "_gen"))
            {
                EntityGeometrySource::Mesh(Mesh3dHandle {
                    slot: slot as u32,
                    generation: generation as u32,
                })
            } else {
                EntityGeometrySource::Empty
            }
        }
        _ => EntityGeometrySource::Empty,
    }
}

fn make_bounds_table(
    vm: &mut Vm,
    min_v: [f32; 3],
    max_v: [f32; 3],
) -> Result<Table, nux_luau_vm::Error> {
    let t = vm.create_table()?;
    t.set(vm, "min", Value::Vector(min_v))?;
    t.set(vm, "max", Value::Vector(max_v))?;
    Ok(t)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IndexBufferFormat {
    Auto,
    U16,
    U32,
}

fn extract_vec3_list(
    vm: &mut Vm,
    val: &Value,
    max_elements: usize,
) -> Result<Vec<[f32; 3]>, HostError> {
    match val {
        Value::Buffer(buf) => buf
            .with_bytes(vm, |bytes| extract_vec3_list_bytes(bytes, max_elements))
            .map_err(HostError::from)?,
        Value::Table(t) => {
            let len = t.len(vm).map_err(HostError::from)?.max(0.0) as usize;
            if len == 0 {
                return Ok(Vec::new());
            }
            let first: Value = t.get(vm, 1i64).map_err(HostError::from)?;
            match first {
                Value::Vector(_) | Value::Table(_) => {
                    if len > max_elements {
                        return Err(host_err(format!(
                            "vertex count {len} exceeds limit ({max_elements})"
                        )));
                    }
                    let mut out = Vec::with_capacity(len);
                    for i in 1..=len {
                        let elem: Value = t.get(vm, i as i64).map_err(HostError::from)?;
                        let v = extract_vec3(vm, &elem)
                            .ok_or_else(|| host_err("expected finite vector in vertex array"))?;
                        out.push(v);
                    }
                    Ok(out)
                }
                Value::Number(_) | Value::Integer(_) => {
                    if len % 3 != 0 {
                        return Err(host_err(
                            "flat numeric position/normal array length must be a multiple of 3",
                        ));
                    }
                    let count = len / 3;
                    if count > max_elements {
                        return Err(host_err(format!(
                            "vertex count {count} exceeds limit ({max_elements})"
                        )));
                    }
                    let mut out = Vec::with_capacity(count);
                    for i in (1..=len).step_by(3) {
                        let x = t.get::<_, f64>(vm, i as i64).ok().and_then(finite_f32);
                        let y = t
                            .get::<_, f64>(vm, (i + 1) as i64)
                            .ok()
                            .and_then(finite_f32);
                        let z = t
                            .get::<_, f64>(vm, (i + 2) as i64)
                            .ok()
                            .and_then(finite_f32);
                        let (Some(x), Some(y), Some(z)) = (x, y, z) else {
                            return Err(host_err("vertex array contains non-finite number"));
                        };
                        out.push([x, y, z]);
                    }
                    Ok(out)
                }
                _ => Err(host_err("expected array of vectors or buffer")),
            }
        }
        _ => Err(host_err("expected array of vectors or buffer")),
    }
}

fn extract_vec2_list(
    vm: &mut Vm,
    val: &Value,
    max_elements: usize,
) -> Result<Vec<[f32; 2]>, HostError> {
    match val {
        Value::Buffer(buf) => buf
            .with_bytes(vm, |bytes| {
                let byte_len = bytes.len();
                if byte_len % 8 != 0 {
                    return Err(host_err(
                        "uv buffer byte length must be a multiple of 8 (f32x2)",
                    ));
                }
                let count = byte_len / 8;
                if count > max_elements {
                    return Err(host_err(format!(
                        "uv count {count} exceeds limit ({max_elements})"
                    )));
                }
                let mut out = Vec::with_capacity(count);
                for chunk in bytes.chunks_exact(8) {
                    let u = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    let v = f32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
                    if !u.is_finite() || !v.is_finite() {
                        return Err(host_err("uv buffer contains non-finite value"));
                    }
                    out.push([u, v]);
                }
                Ok(out)
            })
            .map_err(HostError::from)?,
        Value::Table(t) => {
            let len = t.len(vm).map_err(HostError::from)?.max(0.0) as usize;
            if len == 0 {
                return Ok(Vec::new());
            }
            let first: Value = t.get(vm, 1i64).map_err(HostError::from)?;
            if matches!(first, Value::Table(_) | Value::Vector(_)) {
                if len > max_elements {
                    return Err(host_err(format!(
                        "uv count {len} exceeds limit ({max_elements})"
                    )));
                }
                let mut out = Vec::with_capacity(len);
                for i in 1..=len {
                    let elem: Value = t.get(vm, i as i64).map_err(HostError::from)?;
                    let v = extract_vec3(vm, &elem).ok_or_else(|| host_err("expected uv pair"))?;
                    out.push([v[0], v[1]]);
                }
                Ok(out)
            } else {
                if len % 2 != 0 {
                    return Err(host_err("flat uv array length must be even"));
                }
                let count = len / 2;
                if count > max_elements {
                    return Err(host_err(format!(
                        "uv count {count} exceeds limit ({max_elements})"
                    )));
                }
                let mut out = Vec::with_capacity(count);
                for i in (1..=len).step_by(2) {
                    let u = t.get::<_, f64>(vm, i as i64).ok().and_then(finite_f32);
                    let v = t
                        .get::<_, f64>(vm, (i + 1) as i64)
                        .ok()
                        .and_then(finite_f32);
                    let (Some(u), Some(v)) = (u, v) else {
                        return Err(host_err("uv array contains non-finite value"));
                    };
                    out.push([u, v]);
                }
                Ok(out)
            }
        }
        _ => Err(host_err("expected uv array or buffer")),
    }
}

fn extract_color_list(
    vm: &mut Vm,
    val: &Value,
    max_elements: usize,
) -> Result<Vec<[f32; 4]>, HostError> {
    match val {
        Value::Buffer(buf) => buf
            .with_bytes(vm, |bytes| {
                let byte_len = bytes.len();
                if byte_len % 16 != 0 {
                    return Err(host_err(
                        "color buffer byte length must be a multiple of 16 (f32x4)",
                    ));
                }
                let count = byte_len / 16;
                if count > max_elements {
                    return Err(host_err(format!(
                        "color count {count} exceeds limit ({max_elements})"
                    )));
                }
                let mut out = Vec::with_capacity(count);
                for chunk in bytes.chunks_exact(16) {
                    let r = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    let g = f32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
                    let b = f32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]);
                    let a = f32::from_le_bytes([chunk[12], chunk[13], chunk[14], chunk[15]]);
                    if !r.is_finite() || !g.is_finite() || !b.is_finite() || !a.is_finite() {
                        return Err(host_err("color buffer contains non-finite value"));
                    }
                    out.push([r, g, b, a]);
                }
                Ok(out)
            })
            .map_err(HostError::from)?,
        Value::Table(t) => {
            let len = t.len(vm).map_err(HostError::from)?.max(0.0) as usize;
            if len > max_elements {
                return Err(host_err(format!(
                    "color count {len} exceeds limit ({max_elements})"
                )));
            }
            let mut out = Vec::with_capacity(len);
            for i in 1..=len {
                let elem: Value = t.get(vm, i as i64).map_err(HostError::from)?;
                let rgba = extract_color_linear_rgba(vm, &elem)
                    .ok_or_else(|| host_err("expected Color in colors array"))?;
                out.push(rgba);
            }
            Ok(out)
        }
        _ => Err(host_err("expected colors array or buffer")),
    }
}

fn extract_index_list(
    vm: &mut Vm,
    val: &Value,
    format: IndexBufferFormat,
    vertex_count: usize,
    max_elements: usize,
) -> Result<Vec<u32>, HostError> {
    match val {
        Value::Buffer(buf) => buf
            .with_bytes(vm, |bytes| {
                let byte_len = bytes.len();
                match format {
                    IndexBufferFormat::U16 => {
                        if byte_len % 2 != 0 {
                            return Err(host_err(
                                "u16 indices buffer byte length must be a multiple of 2",
                            ));
                        }
                        let count = byte_len / 2;
                        if count > max_elements {
                            return Err(host_err(format!(
                                "index count {count} exceeds limit ({max_elements})"
                            )));
                        }
                        let mut out = Vec::with_capacity(count);
                        for chunk in bytes.chunks_exact(2) {
                            out.push(u32::from(u16::from_le_bytes([chunk[0], chunk[1]])));
                        }
                        Ok(out)
                    }
                    IndexBufferFormat::U32 => {
                        if byte_len % 4 != 0 {
                            return Err(host_err(
                                "u32 indices buffer byte length must be a multiple of 4",
                            ));
                        }
                        let count = byte_len / 4;
                        if count > max_elements {
                            return Err(host_err(format!(
                                "index count {count} exceeds limit ({max_elements})"
                            )));
                        }
                        let mut out = Vec::with_capacity(count);
                        for chunk in bytes.chunks_exact(4) {
                            out.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
                        }
                        Ok(out)
                    }
                    IndexBufferFormat::Auto => {
                        if byte_len % 2 != 0 {
                            return Err(host_err(
                                "indices buffer byte length must be a multiple of 2 (u16) or 4 (u32)",
                            ));
                        }
                        if byte_len % 4 != 0 {
                            let count = byte_len / 2;
                            if count > max_elements {
                                return Err(host_err(format!(
                                    "index count {count} exceeds limit ({max_elements})"
                                )));
                            }
                            let mut out = Vec::with_capacity(count);
                            for chunk in bytes.chunks_exact(2) {
                                out.push(u32::from(u16::from_le_bytes([chunk[0], chunk[1]])));
                            }
                            return Ok(out);
                        }
                        let u32_count = byte_len / 4;
                        if u32_count > max_elements {
                            return Err(host_err(format!(
                                "index count {u32_count} exceeds limit ({max_elements})"
                            )));
                        }
                        let mut u32_out = Vec::with_capacity(u32_count);
                        let mut u32_all_valid = true;
                        for chunk in bytes.chunks_exact(4) {
                            let idx = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                            if (idx as usize) >= vertex_count {
                                u32_all_valid = false;
                            }
                            u32_out.push(idx);
                        }
                        let u16_count = byte_len / 2;
                        if !u32_all_valid && u16_count <= max_elements {
                            let mut u16_out = Vec::with_capacity(u16_count);
                            let mut u16_all_valid = true;
                            for chunk in bytes.chunks_exact(2) {
                                let idx = u32::from(u16::from_le_bytes([chunk[0], chunk[1]]));
                                if (idx as usize) >= vertex_count {
                                    u16_all_valid = false;
                                    break;
                                }
                                u16_out.push(idx);
                            }
                            if u16_all_valid {
                                return Ok(u16_out);
                            }
                        }
                        Ok(u32_out)
                    }
                }
            })
            .map_err(HostError::from)?,
        Value::Table(t) => {
            let len = t.len(vm).map_err(HostError::from)?.max(0.0) as usize;
            if len > max_elements {
                return Err(host_err(format!(
                    "index count {len} exceeds limit ({max_elements})"
                )));
            }
            let max_idx_val = match format {
                IndexBufferFormat::U16 => f64::from(u16::MAX),
                IndexBufferFormat::Auto | IndexBufferFormat::U32 => f64::from(u32::MAX),
            };
            let mut out = Vec::with_capacity(len);
            for i in 1..=len {
                let n = t.get::<_, f64>(vm, i as i64).map_err(HostError::from)?;
                if !n.is_finite() || n < 0.0 || n > max_idx_val {
                    return Err(host_err("indices array contains invalid index"));
                }
                out.push(n as u32);
            }
            Ok(out)
        }
        _ => Err(host_err("expected indices array or buffer")),
    }
}

// =========================================================================
// Shared Metatables (allocated ONCE per VM)
// =========================================================================

fn build_metatables(
    vm: &mut Vm,
    world: &Rc<RefCell<Scene3dWorld>>,
) -> Result<Scene3dMetatables, ScriptError> {
    let keys = Rc::new(Scene3dKeys::new(vm)?);
    let mat4_mt = build_mat4_metatable(vm, &keys)?;
    let quat_mt = build_quat_metatable(vm, &mat4_mt, &keys)?;
    let material_mt = build_material_metatable(vm, world, &keys)?;
    let mesh_mt = build_mesh_metatable(vm, world, &keys)?;
    let entity_mt = build_entity_metatable(vm, world, &quat_mt, &mat4_mt, &keys)?;
    let batch_mt = build_batch_metatable(vm, world, &keys)?;
    let light_mt = build_light_metatable(vm, world)?;
    let model_asset_mt = build_model_asset_metatable(vm, world)?;
    let image_asset_mt = vm.create_table().map_err(vm_init_err)?;
    let audio_mt = build_audio_metatable(vm, world)?;

    Ok(Scene3dMetatables {
        keys,
        quat_mt,
        mat4_mt,
        entity_mt,
        mesh_mt,
        batch_mt,
        material_mt,
        light_mt,
        model_asset_mt,
        image_asset_mt,
        audio_mt,
    })
}

fn build_mat4_metatable(vm: &mut Vm, keys: &Rc<Scene3dKeys>) -> Result<Table, ScriptError> {
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;

    let mt_mul = mt.clone();
    let k_mul = Rc::clone(keys);
    let mul_fn = vm
        .create_host_function("Mat4.mul", move |ctx| {
            let Some(a) = extract_mat4_arg(ctx, 1) else {
                return Err(host_err("Mat4:mul expected Mat4"));
            };
            if let Some(b) = extract_mat4_arg(ctx, 2) {
                let res = model_math::multiply(&a, &b);
                push_mat4(ctx, res, &mt_mul)?;
                return Ok(1);
            }
            if let Some(p) = extract_vec3_arg(ctx, 2, &k_mul) {
                ctx.push(Value::Vector(model_math::transform_point(&a, p)))?;
                return Ok(1);
            }
            Err(host_err("Mat4 multiply expected Mat4 or vector"))
        })
        .map_err(vm_init_err)?;

    let mt_inv = mt.clone();
    let inv_fn = vm
        .create_host_function("Mat4.invert", move |ctx| {
            let Some(a) = extract_mat4_arg(ctx, 1) else {
                ctx.push(Value::Nil)?;
                return Ok(1);
            };
            if let Some(inv) = spatial::invert_mat4(&a) {
                push_mat4(ctx, inv, &mt_inv)?;
            } else {
                ctx.push(Value::Nil)?;
            }
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let k_pt = Rc::clone(keys);
    let xform_pt = vm
        .create_host_function("Mat4.transformPoint", move |ctx| {
            let Some(a) = extract_mat4_arg(ctx, 1) else {
                ctx.push(Value::Vector([0.0; 3]))?;
                return Ok(1);
            };
            let Some(p) = extract_vec3_arg(ctx, 2, &k_pt) else {
                ctx.push(Value::Vector([0.0; 3]))?;
                return Ok(1);
            };
            ctx.push(Value::Vector(model_math::transform_point(&a, p)))?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let k_dir = Rc::clone(keys);
    let xform_dir = vm
        .create_host_function("Mat4.transformDir", move |ctx| {
            let Some(a) = extract_mat4_arg(ctx, 1) else {
                ctx.push(Value::Vector([0.0; 3]))?;
                return Ok(1);
            };
            let Some(v) = extract_vec3_arg(ctx, 2, &k_dir) else {
                ctx.push(Value::Vector([0.0; 3]))?;
                return Ok(1);
            };
            ctx.push(Value::Vector([
                a[0] * v[0] + a[4] * v[1] + a[8] * v[2],
                a[1] * v[0] + a[5] * v[1] + a[9] * v[2],
                a[2] * v[0] + a[6] * v[1] + a[10] * v[2],
            ]))?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    methods
        .set(vm, "mul", mul_fn.clone())
        .map_err(vm_init_err)?;
    methods
        .set(vm, "multiply", mul_fn.clone())
        .map_err(vm_init_err)?;
    methods
        .set(vm, "invert", inv_fn.clone())
        .map_err(vm_init_err)?;
    methods.set(vm, "inverse", inv_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "transformPoint", xform_pt)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "transformDir", xform_dir)
        .map_err(vm_init_err)?;
    mt.set(vm, "__index", methods).map_err(vm_init_err)?;
    mt.set(vm, "__mul", mul_fn).map_err(vm_init_err)?;
    Ok(mt)
}

fn build_quat_metatable(
    vm: &mut Vm,
    mat4_mt: &Table,
    keys: &Rc<Scene3dKeys>,
) -> Result<Table, ScriptError> {
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;

    let mt_mul = mt.clone();
    let k_mul = Rc::clone(keys);
    let mul_fn = vm
        .create_host_function("Quat.mul", move |ctx| {
            let Some(a) = extract_quat_arg(ctx, 1, &k_mul) else {
                return Err(host_err("Quat:mul expected Quat"));
            };
            if let Some(b) = extract_quat_arg(ctx, 2, &k_mul) {
                push_quat(ctx, quat::mul(a, b), &k_mul, &mt_mul)?;
                return Ok(1);
            }
            if let Some(p) = extract_vec3_arg(ctx, 2, &k_mul) {
                ctx.push(Value::Vector(quat::rotate_vec(a, p)))?;
                return Ok(1);
            }
            Err(host_err("Quat multiply expected Quat or vector"))
        })
        .map_err(vm_init_err)?;

    let mt_norm = mt.clone();
    let k_norm = Rc::clone(keys);
    let norm_fn = vm
        .create_host_function("Quat.normalize", move |ctx| {
            let q = extract_quat_arg(ctx, 1, &k_norm).unwrap_or(quat::IDENTITY);
            push_quat(ctx, quat::normalize(q), &k_norm, &mt_norm)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let mt_inv = mt.clone();
    let k_inv = Rc::clone(keys);
    let inv_fn = vm
        .create_host_function("Quat.inverse", move |ctx| {
            let q = extract_quat_arg(ctx, 1, &k_inv).unwrap_or(quat::IDENTITY);
            push_quat(ctx, quat::inverse(q), &k_inv, &mt_inv)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let k_rot = Rc::clone(keys);
    let rot_fn = vm
        .create_host_function("Quat.rotate", move |ctx| {
            let q = extract_quat_arg(ctx, 1, &k_rot).unwrap_or(quat::IDENTITY);
            let v = extract_vec3_arg(ctx, 2, &k_rot).unwrap_or([0.0; 3]);
            ctx.push(Value::Vector(quat::rotate_vec(q, v)))?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let k_euler = Rc::clone(keys);
    let to_euler_fn = vm
        .create_host_function("Quat.toEuler", move |ctx| {
            let q = extract_quat_arg(ctx, 1, &k_euler).unwrap_or(quat::IDENTITY);
            ctx.push(Value::Vector(quat::to_euler_yxz(q)))?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let mat4_mt_c = mat4_mt.clone();
    let k_mat = Rc::clone(keys);
    let to_matrix_fn = vm
        .create_host_function("Quat.toMatrix", move |ctx| {
            let q = extract_quat_arg(ctx, 1, &k_mat).unwrap_or(quat::IDENTITY);
            push_mat4(ctx, quat::to_matrix(q), &mat4_mt_c)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    methods
        .set(vm, "mul", mul_fn.clone())
        .map_err(vm_init_err)?;
    methods.set(vm, "normalize", norm_fn).map_err(vm_init_err)?;
    methods.set(vm, "inverse", inv_fn).map_err(vm_init_err)?;
    methods.set(vm, "rotate", rot_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "toEuler", to_euler_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "toMatrix", to_matrix_fn)
        .map_err(vm_init_err)?;
    mt.set(vm, "__index", methods).map_err(vm_init_err)?;
    mt.set(vm, "__mul", mul_fn).map_err(vm_init_err)?;
    Ok(mt)
}

fn build_material_metatable(
    vm: &mut Vm,
    world: &Rc<RefCell<Scene3dWorld>>,
    keys: &Rc<Scene3dKeys>,
) -> Result<Table, ScriptError> {
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;

    let w_clone = Rc::clone(world);
    let mt_clone = mt.clone();
    let clone_fn = vm
        .create_function("Material3D.clone", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_material_handle(ctx, v)) else {
                return Err(host_err("Material3D:clone invalid handle"));
            };
            let new_h = w_clone.borrow_mut().clone_material(h).map_err(host_err)?;
            let t = make_material_handle_table(ctx, new_h, &mt_clone).map_err(HostError::from)?;
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    let w_set = Rc::clone(world);
    let k_set = Rc::clone(keys);
    let set_fn = vm
        .create_host_function("Material3D.set", move |ctx| {
            let Some(h) = read_material_handle_arg(ctx, 1, &k_set) else {
                return Ok(0);
            };
            enum SetOutcome {
                Done,
                NeedFallback {
                    field: String,
                    kind: nux_render_api::UniformFieldKind,
                },
            }
            let outcome: Result<SetOutcome, HostError> = match ctx.with_string_arg(2, |bytes| {
                let Ok(field) = std::str::from_utf8(bytes) else {
                    return Err(host_err("Material3D:set expected string field name"));
                };
                if ctx.top() < 3 {
                    return Err(host_err("Material3D:set missing value"));
                }
                let kind = {
                    let w = w_set.borrow();
                    if !w.material_alive(h) {
                        return Ok(SetOutcome::Done);
                    }
                    let aid = w.materials[h.slot as usize].shader_asset_id;
                    let reg = w.registry.borrow();
                    reg.shaders_by_id
                        .get(&aid)
                        .and_then(|a| a.interface.fields.iter().find(|u| u.name == field))
                        .map(|f| f.kind)
                };
                let Some(kind) = kind else {
                    return Err(host_err(format!(
                        "Material3D:set unknown uniform '{field}'"
                    )));
                };
                let uniform_val = match kind {
                    nux_render_api::UniformFieldKind::F32 => {
                        let f = arg_f32(ctx, 3)
                            .ok_or_else(|| host_err("Material3D:set expected finite number"))?;
                        ShaderUniformValue::Float(f)
                    }
                    nux_render_api::UniformFieldKind::I32 => {
                        let f = arg_f64_finite(ctx, 3)
                            .ok_or_else(|| host_err("Material3D:set expected integer"))?;
                        ShaderUniformValue::Int(f as i32)
                    }
                    nux_render_api::UniformFieldKind::U32 => {
                        let f = arg_f64_finite(ctx, 3)
                            .ok_or_else(|| host_err("Material3D:set expected unsigned integer"))?;
                        ShaderUniformValue::Uint(f.max(0.0) as u32)
                    }
                    nux_render_api::UniformFieldKind::Bool => {
                        let b = if let Some(b) = ctx.arg_bool(3) {
                            b
                        } else if let Some(n) = ctx.arg_f64(3) {
                            n != 0.0
                        } else {
                            false
                        };
                        ShaderUniformValue::Bool(b)
                    }
                    nux_render_api::UniformFieldKind::Vec2 => {
                        if let Some(v) = extract_vec3_arg_raw(ctx, 3, &k_set) {
                            ShaderUniformValue::Vec2([v[0], v[1]])
                        } else if ctx.arg_table_has_metatable(3) {
                            return Ok(SetOutcome::NeedFallback {
                                field: field.to_owned(),
                                kind,
                            });
                        } else {
                            return Err(host_err("Material3D:set expected vec2"));
                        }
                    }
                    nux_render_api::UniformFieldKind::Vec3 => {
                        if let Some(v) = extract_vec3_arg_raw(ctx, 3, &k_set).or_else(|| {
                            extract_color_rgba_arg_raw(ctx, 3, &k_set).map(|c| [c[0], c[1], c[2]])
                        }) {
                            ShaderUniformValue::Vec3(v)
                        } else if ctx.arg_is_table(3) {
                            return Ok(SetOutcome::NeedFallback {
                                field: field.to_owned(),
                                kind,
                            });
                        } else {
                            return Err(host_err("Material3D:set expected vector/vec3"));
                        }
                    }
                    nux_render_api::UniformFieldKind::Vec4 => {
                        if let Some(c) = extract_color_rgba_arg_raw(ctx, 3, &k_set) {
                            ShaderUniformValue::Vec4(c)
                        } else if ctx.arg_is_table(3) {
                            return Ok(SetOutcome::NeedFallback {
                                field: field.to_owned(),
                                kind,
                            });
                        } else {
                            return Err(host_err("Material3D:set expected color or vec4"));
                        }
                    }
                    nux_render_api::UniformFieldKind::Color => {
                        if let Some(c) = extract_color_rgba_arg_raw(ctx, 3, &k_set) {
                            let packed = (((c[3].clamp(0.0, 1.0) * 255.0).round() as u32) << 24)
                                | (((c[0].clamp(0.0, 1.0) * 255.0).round() as u32) << 16)
                                | (((c[1].clamp(0.0, 1.0) * 255.0).round() as u32) << 8)
                                | ((c[2].clamp(0.0, 1.0) * 255.0).round() as u32);
                            ShaderUniformValue::Color(packed)
                        } else if ctx.arg_is_table(3) {
                            return Ok(SetOutcome::NeedFallback {
                                field: field.to_owned(),
                                kind,
                            });
                        } else {
                            return Err(host_err("Material3D:set expected Color"));
                        }
                    }
                };
                w_set
                    .borrow_mut()
                    .set_material_uniform(h, field, uniform_val)
                    .map_err(host_err)?;
                Ok(SetOutcome::Done)
            }) {
                Some(res) => res,
                None => Err(host_err("Material3D:set expected string field name")),
            };
            if let SetOutcome::NeedFallback { field, kind } = outcome? {
                let raw_val = ctx.value(3)?;
                let uniform_val = match kind {
                    nux_render_api::UniformFieldKind::Vec2 => {
                        let v = extract_vec3(ctx, &raw_val)
                            .ok_or_else(|| host_err("Material3D:set expected vec2"))?;
                        ShaderUniformValue::Vec2([v[0], v[1]])
                    }
                    nux_render_api::UniformFieldKind::Vec3 => {
                        let v = extract_vec3(ctx, &raw_val)
                            .or_else(|| {
                                extract_color_rgba(ctx, &raw_val).map(|c| [c[0], c[1], c[2]])
                            })
                            .ok_or_else(|| host_err("Material3D:set expected vector/vec3"))?;
                        ShaderUniformValue::Vec3(v)
                    }
                    nux_render_api::UniformFieldKind::Vec4 => {
                        let c = extract_color_rgba(ctx, &raw_val)
                            .ok_or_else(|| host_err("Material3D:set expected color or vec4"))?;
                        ShaderUniformValue::Vec4(c)
                    }
                    nux_render_api::UniformFieldKind::Color => {
                        let c = extract_color_rgba(ctx, &raw_val)
                            .ok_or_else(|| host_err("Material3D:set expected Color"))?;
                        let packed = (((c[3].clamp(0.0, 1.0) * 255.0).round() as u32) << 24)
                            | (((c[0].clamp(0.0, 1.0) * 255.0).round() as u32) << 16)
                            | (((c[1].clamp(0.0, 1.0) * 255.0).round() as u32) << 8)
                            | ((c[2].clamp(0.0, 1.0) * 255.0).round() as u32);
                        ShaderUniformValue::Color(packed)
                    }
                    _ => return Ok(0),
                };
                w_set
                    .borrow_mut()
                    .set_material_uniform(h, &field, uniform_val)
                    .map_err(host_err)?;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_tex = Rc::clone(world);
    let set_tex_fn = vm
        .create_function("Material3D.setTexture", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_material_handle(ctx, v)) else {
                return Ok(());
            };
            let Some(slot_name) = val_string(ctx, args.0.get(1)) else {
                return Err(host_err("Material3D:setTexture expected slot name string"));
            };
            let binding_opt = {
                let w = w_tex.borrow();
                if !w.material_alive(h) {
                    return Ok(());
                }
                let aid = w.materials[h.slot as usize].shader_asset_id;
                let reg = w.registry.borrow();
                reg.shaders_by_id.get(&aid).and_then(|a| {
                    a.interface
                        .textures
                        .iter()
                        .find(|t| t.name == slot_name)
                        .map(|t| t.binding)
                })
            };
            let Some(binding) = binding_opt else {
                return Err(host_err(format!(
                    "Material3D:setTexture unknown texture slot '{slot_name}'"
                )));
            };
            // Extract Luau texture fields BEFORE borrowing `world` mutably so
            // any `__index` metamethod on a proxy table can safely read `scene.*`
            // without triggering a RefCell re-entrancy panic.
            enum TexArg {
                Clear,
                Video(Option<(VideoId, u64)>),
                Image(ScriptAssetRef),
                Ignore,
            }
            let parsed_arg = match args.0.get(2) {
                None | Some(Value::Nil) => TexArg::Clear,
                Some(Value::Table(t)) => {
                    let kind = t.get::<_, Option<String>>(ctx, "_kind").ok().flatten();
                    let path = t.get::<_, Option<String>>(ctx, "_path").ok().flatten();
                    let asset_id = t
                        .get::<_, f64>(ctx, "_asset_id")
                        .ok()
                        .filter(|v| v.is_finite() && *v >= 0.0 && *v < f64::from(u32::MAX))
                        .map(|v| v as u32);
                    if kind.as_deref() == Some("video") {
                        let vid = t
                            .get::<_, f64>(ctx, "_video_id")
                            .ok()
                            .filter(|v| v.is_finite() && *v >= 0.0 && *v < f64::from(u32::MAX))
                            .map(|v| VideoId(v as u32))
                            .filter(|v| v.is_some());
                        let token = t
                            .get::<_, f64>(ctx, "_video_token")
                            .ok()
                            .filter(|v| v.is_finite() && *v >= 1.0 && *v < ((1u64 << 53) as f64))
                            .map(|v| v as u64);
                        TexArg::Video(vid.zip(token))
                    } else if let Some(aid) = asset_id {
                        TexArg::Image(ScriptAssetRef::Id(aid))
                    } else if let Some(path) = path {
                        TexArg::Image(ScriptAssetRef::Name(path))
                    } else {
                        TexArg::Ignore
                    }
                }
                Some(Value::String(s)) => match s.to_str(ctx) {
                    Ok(path) => TexArg::Image(ScriptAssetRef::Name(path)),
                    Err(_) => TexArg::Ignore,
                },
                _ => TexArg::Ignore,
            };
            let mut w = w_tex.borrow_mut();
            if !w.material_alive(h) {
                return Ok(());
            }
            match parsed_arg {
                TexArg::Clear => {
                    let m = &mut w.materials[h.slot as usize];
                    m.image_bindings.remove(&binding);
                    m.video_bindings.remove(&binding);
                    w.dirty_render = true;
                }
                TexArg::Video(vid_tok) => {
                    // Validate cached video handle against live binding generation so a
                    // retired/reused VideoId from a stale local table can never bind
                    // an unrelated video stream.
                    let live_vid = vid_tok.and_then(|(vid, tok)| w.resolve_video_token(tok, vid));
                    let m = &mut w.materials[h.slot as usize];
                    m.image_bindings.remove(&binding);
                    if let Some(vid) = live_vid {
                        m.video_bindings.insert(binding, (slot_name, vid));
                    } else {
                        m.video_bindings.remove(&binding);
                    }
                    w.dirty_render = true;
                }
                TexArg::Image(path) => {
                    let m = &mut w.materials[h.slot as usize];
                    m.video_bindings.remove(&binding);
                    m.image_bindings.insert(binding, (slot_name, path));
                    w.dirty_render = true;
                }
                TexArg::Ignore => {}
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_alpha = Rc::clone(world);
    let set_alpha_fn = vm
        .create_function("Material3D.setAlphaMode", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_material_handle(ctx, v)) else {
                return Ok(());
            };
            let mode = val_string(ctx, args.0.get(1));
            let mut w = w_alpha.borrow_mut();
            if !w.material_alive(h) {
                return Ok(());
            }
            w.materials[h.slot as usize].alpha_mode_override = match mode.as_deref() {
                Some("opaque") => Some(0),
                Some("mask") => Some(1),
                Some("blend") => Some(2),
                Some("add") => Some(3),
                _ => None,
            };
            w.dirty_render = true;
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_ds = Rc::clone(world);
    let k_ds = Rc::clone(keys);
    let set_ds_fn = vm
        .create_host_function("Material3D.setDoubleSided", move |ctx| {
            let Some(h) = read_material_handle_arg(ctx, 1, &k_ds) else {
                return Ok(0);
            };
            let ds = ctx.arg_bool(2);
            let mut w = w_ds.borrow_mut();
            if !w.material_alive(h) {
                return Ok(0);
            }
            w.materials[h.slot as usize].double_sided_override = ds;
            w.dirty_render = true;
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let k_eq = Rc::clone(keys);
    let eq_fn = vm
        .create_host_function("Material3D.__eq", move |ctx| {
            let a = read_material_handle_arg(ctx, 1, &k_eq);
            let b = read_material_handle_arg(ctx, 2, &k_eq);
            ctx.push(a.is_some() && a == b)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_alive = Rc::clone(world);
    let k_alive = Rc::clone(keys);
    let alive_fn = vm
        .create_host_function("Material3D.alive", move |ctx| {
            let Some(h) = read_material_handle_arg(ctx, 1, &k_alive) else {
                ctx.push(false)?;
                return Ok(1);
            };
            ctx.push(w_alive.borrow().material_alive(h))?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_destroy = Rc::clone(world);
    let destroy_fn = vm
        .create_function("Material3D.destroy", move |ctx, args: MultiValue| {
            if let Some(h) = args.0.first().and_then(|v| read_material_handle(ctx, v)) {
                let mut w = w_destroy.borrow_mut();
                w.input_owned_materials.retain(|_, v| *v != h);
                w.destroy_material(h);
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    methods.set(vm, "alive", alive_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "destroy", destroy_fn)
        .map_err(vm_init_err)?;
    methods.set(vm, "clone", clone_fn).map_err(vm_init_err)?;
    methods.set(vm, "set", set_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "setTexture", set_tex_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setAlphaMode", set_alpha_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setDoubleSided", set_ds_fn)
        .map_err(vm_init_err)?;
    mt.set(vm, "__index", methods).map_err(vm_init_err)?;
    mt.set(vm, "__eq", eq_fn).map_err(vm_init_err)?;
    Ok(mt)
}

fn build_mesh_metatable(
    vm: &mut Vm,
    world: &Rc<RefCell<Scene3dWorld>>,
    keys: &Rc<Scene3dKeys>,
) -> Result<Table, ScriptError> {
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;

    let w_upd = Rc::clone(world);
    let k_upd = Rc::clone(keys);
    let upd_pos = vm
        .create_host_function("Mesh3D.updatePositions", move |ctx| {
            let Some(h) = read_mesh_handle_arg(ctx, 1, &k_upd) else {
                return Ok(0);
            };
            if ctx.top() < 2 {
                return Err(host_err("Mesh3D:updatePositions missing positions"));
            }
            let max_verts = {
                let w = w_upd.borrow();
                if !w.mesh_alive(h) {
                    return Ok(0);
                }
                w.meshes[h.slot as usize]
                    .mesh
                    .vertices
                    .len()
                    .min(MAX_PROCEDURAL_VERTICES)
            };
            let positions = if let Some(res) =
                ctx.with_buffer_arg(2, |bytes| extract_vec3_list_bytes(bytes, max_verts))
            {
                res?
            } else {
                let pos_val = ctx.value(2)?;
                extract_vec3_list(ctx, &pos_val, max_verts)?
            };
            let recompute = ctx.arg_bool(3).unwrap_or(true);
            w_upd
                .borrow_mut()
                .update_mesh_positions(h, &positions, recompute)
                .map_err(host_err)?;
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_bounds = Rc::clone(world);
    let k_bounds = Rc::clone(keys);
    let bounds_fn = vm
        .create_host_function("Mesh3D.bounds", move |ctx| {
            let (min_v, max_v) = read_mesh_handle_arg(ctx, 1, &k_bounds)
                .map(|h| {
                    let w = w_bounds.borrow();
                    if w.mesh_alive(h) {
                        let b = w.meshes[h.slot as usize].bounds;
                        (b.min, b.max)
                    } else {
                        ([0.0; 3], [0.0; 3])
                    }
                })
                .unwrap_or(([0.0; 3], [0.0; 3]));
            push_bounds(ctx, min_v, max_v, &k_bounds)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_vc = Rc::clone(world);
    let k_vc = Rc::clone(keys);
    let vc_fn = vm
        .create_host_function("Mesh3D.vertexCount", move |ctx| {
            let count = read_mesh_handle_arg(ctx, 1, &k_vc).map_or(0.0, |h| {
                let w = w_vc.borrow();
                if w.mesh_alive(h) {
                    w.meshes[h.slot as usize].mesh.vertices.len() as f64
                } else {
                    0.0
                }
            });
            ctx.push(count)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_tc = Rc::clone(world);
    let k_tc = Rc::clone(keys);
    let tc_fn = vm
        .create_host_function("Mesh3D.triangleCount", move |ctx| {
            let count = read_mesh_handle_arg(ctx, 1, &k_tc).map_or(0.0, |h| {
                let w = w_tc.borrow();
                if w.mesh_alive(h) {
                    (w.meshes[h.slot as usize].mesh.indices.len() / 3) as f64
                } else {
                    0.0
                }
            });
            ctx.push(count)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let k_eq = Rc::clone(keys);
    let eq_fn = vm
        .create_host_function("Mesh3D.__eq", move |ctx| {
            let a = read_mesh_handle_arg(ctx, 1, &k_eq);
            let b = read_mesh_handle_arg(ctx, 2, &k_eq);
            ctx.push(a.is_some() && a == b)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_alive = Rc::clone(world);
    let k_alive = Rc::clone(keys);
    let alive_fn = vm
        .create_host_function("Mesh3D.alive", move |ctx| {
            let alive = read_mesh_handle_arg(ctx, 1, &k_alive)
                .is_some_and(|h| w_alive.borrow().mesh_alive(h));
            ctx.push(alive)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_destroy = Rc::clone(world);
    let destroy_fn = vm
        .create_function("Mesh3D.destroy", move |ctx, args: MultiValue| {
            if let Some(h) = args.0.first().and_then(|v| read_mesh_handle(ctx, v)) {
                w_destroy.borrow_mut().destroy_mesh(h);
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    methods.set(vm, "alive", alive_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "destroy", destroy_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "updatePositions", upd_pos)
        .map_err(vm_init_err)?;
    methods.set(vm, "bounds", bounds_fn).map_err(vm_init_err)?;
    methods.set(vm, "vertexCount", vc_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "triangleCount", tc_fn)
        .map_err(vm_init_err)?;
    mt.set(vm, "__index", methods).map_err(vm_init_err)?;
    mt.set(vm, "__eq", eq_fn).map_err(vm_init_err)?;
    Ok(mt)
}

fn build_entity_metatable(
    vm: &mut Vm,
    world: &Rc<RefCell<Scene3dWorld>>,
    quat_mt: &Table,
    mat4_mt: &Table,
    keys: &Rc<Scene3dKeys>,
) -> Result<Table, ScriptError> {
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;

    // Value equality by (slot, generation)
    let k_eq = Rc::clone(keys);
    let eq_fn = vm
        .create_host_function("Entity3D.__eq", move |ctx| {
            let a = read_entity_handle_arg(ctx, 1, &k_eq);
            let b = read_entity_handle_arg(ctx, 2, &k_eq);
            ctx.push(a.is_some() && a == b)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_alive = Rc::clone(world);
    let k_alive = Rc::clone(keys);
    let alive_fn = vm
        .create_host_function("Entity3D.alive", move |ctx| {
            let alive = read_entity_handle_arg(ctx, 1, &k_alive)
                .is_some_and(|h| w_alive.borrow().entity_alive(h));
            ctx.push(alive)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_destroy = Rc::clone(world);
    let k_destroy = Rc::clone(keys);
    let destroy_fn = vm
        .create_host_function("Entity3D.destroy", move |ctx| {
            if let Some(h) = read_entity_handle_arg(ctx, 1, &k_destroy) {
                w_destroy.borrow_mut().destroy_entity(h);
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_parent = Rc::clone(world);
    let k_parent = Rc::clone(keys);
    let set_parent_fn = vm
        .create_host_function("Entity3D.setParent", move |ctx| {
            let Some(child) = read_entity_handle_arg(ctx, 1, &k_parent) else {
                return Ok(0);
            };
            let parent = if ctx.top() < 2 || ctx.arg_is_nil(2) {
                None
            } else {
                Some(
                    read_entity_handle_arg(ctx, 2, &k_parent)
                        .ok_or_else(|| host_err("Entity3D:setParent expected Entity3D or nil"))?,
                )
            };
            w_parent
                .borrow_mut()
                .set_entity_parent(child, parent)
                .map_err(host_err)?;
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_set_pos = Rc::clone(world);
    let k_set_pos = Rc::clone(keys);
    let set_pos_fn = vm
        .create_host_function("Entity3D.setPosition", move |ctx| {
            let Some(h) = read_entity_handle_arg(ctx, 1, &k_set_pos) else {
                return Ok(0);
            };
            let pos = if ctx.top() >= 4 {
                match (arg_f32(ctx, 2), arg_f32(ctx, 3), arg_f32(ctx, 4)) {
                    (Some(x), Some(y), Some(z)) => Some([x, y, z]),
                    _ => None,
                }
            } else {
                extract_vec3_arg(ctx, 2, &k_set_pos)
            };
            let Some(pos) = pos else {
                return Ok(0);
            };
            let mut w = w_set_pos.borrow_mut();
            if w.entity_alive(h) {
                let i = h.slot as usize;
                w.local_pos[i] = pos;
                w.dirty_world[i] = true;
                w.dirty_transforms = true;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_get_pos = Rc::clone(world);
    let k_get_pos = Rc::clone(keys);
    let get_pos_fn = vm
        .create_host_function("Entity3D.position", move |ctx| {
            let pos = read_entity_handle_arg(ctx, 1, &k_get_pos).map_or([0.0; 3], |h| {
                let w = w_get_pos.borrow();
                if w.entity_alive(h) {
                    w.local_pos[h.slot as usize]
                } else {
                    [0.0; 3]
                }
            });
            ctx.push(Value::Vector(pos))?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_set_rot = Rc::clone(world);
    let k_set_rot = Rc::clone(keys);
    let set_rot_fn = vm
        .create_host_function("Entity3D.setRotation", move |ctx| {
            let Some(h) = read_entity_handle_arg(ctx, 1, &k_set_rot) else {
                return Ok(0);
            };
            let Some(q) = extract_quat_arg(ctx, 2, &k_set_rot) else {
                return Ok(0);
            };
            let mut w = w_set_rot.borrow_mut();
            if w.entity_alive(h) {
                let i = h.slot as usize;
                w.local_rot[i] = q;
                w.dirty_world[i] = true;
                w.dirty_transforms = true;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_get_rot = Rc::clone(world);
    let qmt_get = quat_mt.clone();
    let k_get_rot = Rc::clone(keys);
    let get_rot_fn = vm
        .create_host_function("Entity3D.rotation", move |ctx| {
            let q = read_entity_handle_arg(ctx, 1, &k_get_rot)
                .and_then(|h| {
                    let w = w_get_rot.borrow();
                    w.entity_alive(h).then(|| w.local_rot[h.slot as usize])
                })
                .unwrap_or(quat::IDENTITY);
            push_quat(ctx, q, &k_get_rot, &qmt_get)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_set_euler = Rc::clone(world);
    let k_set_euler = Rc::clone(keys);
    let set_euler_fn = vm
        .create_host_function("Entity3D.setEuler", move |ctx| {
            let Some(h) = read_entity_handle_arg(ctx, 1, &k_set_euler) else {
                return Ok(0);
            };
            let euler = if ctx.top() >= 4 {
                match (arg_f32(ctx, 2), arg_f32(ctx, 3), arg_f32(ctx, 4)) {
                    (Some(rx), Some(ry), Some(rz)) => Some([rx, ry, rz]),
                    _ => None,
                }
            } else {
                extract_vec3_arg(ctx, 2, &k_set_euler)
            };
            let Some([rx, ry, rz]) = euler else {
                return Ok(0);
            };
            let mut w = w_set_euler.borrow_mut();
            if w.entity_alive(h) {
                let i = h.slot as usize;
                w.local_rot[i] = quat::from_euler_yxz(rx, ry, rz);
                w.dirty_world[i] = true;
                w.dirty_transforms = true;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_set_scale = Rc::clone(world);
    let k_set_scale = Rc::clone(keys);
    let set_scale_fn = vm
        .create_host_function("Entity3D.setScale", move |ctx| {
            let Some(h) = read_entity_handle_arg(ctx, 1, &k_set_scale) else {
                return Ok(0);
            };
            let scale = if ctx.top() >= 4 {
                match (arg_f32(ctx, 2), arg_f32(ctx, 3), arg_f32(ctx, 4)) {
                    (Some(x), Some(y), Some(z)) => Some([x, y, z]),
                    _ => None,
                }
            } else {
                extract_scale_arg(ctx, 2, &k_set_scale)
            };
            let Some(scale) = scale else {
                return Ok(0);
            };
            let mut w = w_set_scale.borrow_mut();
            if w.entity_alive(h) {
                let i = h.slot as usize;
                w.local_scale[i] = scale;
                w.dirty_world[i] = true;
                w.dirty_transforms = true;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_get_scale = Rc::clone(world);
    let k_get_scale = Rc::clone(keys);
    let get_scale_fn = vm
        .create_host_function("Entity3D.scale", move |ctx| {
            let scale = read_entity_handle_arg(ctx, 1, &k_get_scale).map_or([1.0; 3], |h| {
                let w = w_get_scale.borrow();
                if w.entity_alive(h) {
                    w.local_scale[h.slot as usize]
                } else {
                    [1.0; 3]
                }
            });
            ctx.push(Value::Vector(scale))?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_look = Rc::clone(world);
    let k_look = Rc::clone(keys);
    let look_fn = vm
        .create_host_function("Entity3D.lookAt", move |ctx| {
            let Some(h) = read_entity_handle_arg(ctx, 1, &k_look) else {
                return Ok(0);
            };
            let Some(target) = extract_vec3_arg(ctx, 2, &k_look) else {
                return Ok(0);
            };
            let up = extract_vec3_arg(ctx, 3, &k_look).unwrap_or([0.0, 1.0, 0.0]);
            let mut w = w_look.borrow_mut();
            if w.entity_alive(h) {
                let i = h.slot as usize;
                let pos = w.local_pos[i];
                let fwd = [target[0] - pos[0], target[1] - pos[1], target[2] - pos[2]];
                w.local_rot[i] = quat::look_rotation(fwd, up);
                w.dirty_world[i] = true;
                w.dirty_transforms = true;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_wpos = Rc::clone(world);
    let k_wpos = Rc::clone(keys);
    let wpos_fn = vm
        .create_host_function("Entity3D.worldPosition", move |ctx| {
            let pos = read_entity_handle_arg(ctx, 1, &k_wpos).map_or([0.0; 3], |h| {
                let mut w = w_wpos.borrow_mut();
                if w.entity_alive(h) {
                    w.update_world_transforms();
                    let m = w.world_matrix[h.slot as usize];
                    [m[12], m[13], m[14]]
                } else {
                    [0.0; 3]
                }
            });
            ctx.push(Value::Vector(pos))?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_wmat = Rc::clone(world);
    let mmt_wmat = mat4_mt.clone();
    let k_wmat = Rc::clone(keys);
    let wmat_fn = vm
        .create_host_function("Entity3D.worldMatrix", move |ctx| {
            let m = read_entity_handle_arg(ctx, 1, &k_wmat)
                .map(|h| {
                    let mut w = w_wmat.borrow_mut();
                    if w.entity_alive(h) {
                        w.update_world_transforms();
                        w.world_matrix[h.slot as usize]
                    } else {
                        model_math::IDENTITY
                    }
                })
                .unwrap_or(model_math::IDENTITY);
            push_mat4(ctx, m, &mmt_wmat)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_wb = Rc::clone(world);
    let k_wb = Rc::clone(keys);
    let wb_fn = vm
        .create_host_function("Entity3D.worldBounds", move |ctx| {
            let (bmin, bmax) = read_entity_handle_arg(ctx, 1, &k_wb)
                .map(|h| {
                    let mut w = w_wb.borrow_mut();
                    if w.entity_alive(h) {
                        w.entity_world_aabb(h.slot as usize)
                    } else {
                        ([0.0; 3], [0.0; 3])
                    }
                })
                .unwrap_or(([0.0; 3], [0.0; 3]));
            push_bounds(ctx, bmin, bmax, &k_wb)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_vis = Rc::clone(world);
    let k_vis = Rc::clone(keys);
    let set_vis_fn = vm
        .create_host_function("Entity3D.setVisible", move |ctx| {
            let Some(h) = read_entity_handle_arg(ctx, 1, &k_vis) else {
                return Ok(0);
            };
            let vis = ctx.arg_bool(2).unwrap_or(true);
            let mut w = w_vis.borrow_mut();
            if w.entity_alive(h) {
                w.visible[h.slot as usize] = vis;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_get_vis = Rc::clone(world);
    let k_get_vis = Rc::clone(keys);
    let get_vis_fn = vm
        .create_host_function("Entity3D.visible", move |ctx| {
            let vis = read_entity_handle_arg(ctx, 1, &k_get_vis).is_some_and(|h| {
                let w = w_get_vis.borrow();
                w.entity_alive(h) && w.visible[h.slot as usize]
            });
            ctx.push(vis)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_cs = Rc::clone(world);
    let k_cs = Rc::clone(keys);
    let set_cs_fn = vm
        .create_host_function("Entity3D.setCastShadow", move |ctx| {
            let Some(h) = read_entity_handle_arg(ctx, 1, &k_cs) else {
                return Ok(0);
            };
            let v = ctx.arg_bool(2).unwrap_or(true);
            let mut w = w_cs.borrow_mut();
            if w.entity_alive(h) {
                w.cast_shadow[h.slot as usize] = v;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_rs = Rc::clone(world);
    let k_rs = Rc::clone(keys);
    let set_rs_fn = vm
        .create_host_function("Entity3D.setReceiveShadow", move |ctx| {
            let Some(h) = read_entity_handle_arg(ctx, 1, &k_rs) else {
                return Ok(0);
            };
            let v = ctx.arg_bool(2).unwrap_or(true);
            let mut w = w_rs.borrow_mut();
            if w.entity_alive(h) {
                w.receive_shadow[h.slot as usize] = v;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_stag = Rc::clone(world);
    let set_tag_fn = vm
        .create_function("Entity3D.setTag", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
                return Ok(());
            };
            let tag = val_string(ctx, args.0.get(1)).unwrap_or_default();
            let mut w = w_stag.borrow_mut();
            w.set_entity_tag(h, tag).map_err(host_err)?;
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_gtag = Rc::clone(world);
    let get_tag_fn = vm
        .create_function("Entity3D.tag", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
                return Ok(String::new());
            };
            let w = w_gtag.borrow();
            if w.entity_alive(h) {
                Ok(w.tags[h.slot as usize].clone())
            } else {
                Ok(String::new())
            }
        })
        .map_err(vm_init_err)?;

    let w_slayer = Rc::clone(world);
    let k_slayer = Rc::clone(keys);
    let set_layer_fn = vm
        .create_host_function("Entity3D.setLayerMask", move |ctx| {
            let Some(h) = read_entity_handle_arg(ctx, 1, &k_slayer) else {
                return Ok(0);
            };
            let mask = arg_f64_finite(ctx, 2).unwrap_or(1.0) as u32;
            let mut w = w_slayer.borrow_mut();
            if w.entity_alive(h) {
                w.layer_mask[h.slot as usize] = mask;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_glayer = Rc::clone(world);
    let k_glayer = Rc::clone(keys);
    let get_layer_fn = vm
        .create_host_function("Entity3D.layerMask", move |ctx| {
            let mask = read_entity_handle_arg(ctx, 1, &k_glayer).map_or(0.0, |h| {
                let w = w_glayer.borrow();
                if w.entity_alive(h) {
                    f64::from(w.layer_mask[h.slot as usize])
                } else {
                    0.0
                }
            });
            ctx.push(mask)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_col = Rc::clone(world);
    let set_col_fn = vm
        .create_function("Entity3D.setCollider", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
                return Ok(());
            };
            let kind = match val_string(ctx, args.0.get(1)).as_deref() {
                Some("none") => ColliderKind::None,
                Some("sphere") => ColliderKind::Sphere,
                Some("mesh") => ColliderKind::Mesh,
                _ => ColliderKind::Aabb,
            };
            let mut w = w_col.borrow_mut();
            if w.entity_alive(h) {
                w.collider[h.slot as usize] = kind;
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_mat = Rc::clone(world);
    let set_mat_fn = vm
        .create_function("Entity3D.setMaterial", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
                return Ok(());
            };
            let mh = match args.0.get(1) {
                None | Some(Value::Nil) => None,
                Some(v) => read_material_handle(ctx, v),
            };
            let slot_arg = args.0.get(2);
            let mut w = w_mat.borrow_mut();
            if !w.entity_alive(h) {
                return Ok(());
            }
            let i = h.slot as usize;
            const MAX_ENTITY_SLOT_OVERRIDES: usize = 64;
            match slot_arg {
                None | Some(Value::Nil) => {
                    w.default_material[i] = mh;
                }
                Some(Value::Number(n)) if n.is_finite() && *n >= 0.0 => {
                    let sidx = *n as usize;
                    let valid_slot = match w.source[i] {
                        EntityGeometrySource::Model { asset_id, .. } => {
                            let reg = w.registry.borrow();
                            reg.models_by_id
                                .get(&asset_id)
                                .is_some_and(|a| sidx < a.model.materials.len().max(1))
                        }
                        _ => false,
                    };
                    if valid_slot {
                        if let Some(m) = mh {
                            if w.slot_materials[i].contains_key(&sidx)
                                || w.slot_materials[i].len() < MAX_ENTITY_SLOT_OVERRIDES
                            {
                                w.named_slot_materials[i]
                                    .retain(|_, (prev_idx, _)| *prev_idx != Some(sidx));
                                w.slot_materials[i].insert(sidx, m);
                            }
                        } else {
                            w.named_slot_materials[i]
                                .retain(|_, (prev_idx, _)| *prev_idx != Some(sidx));
                            w.slot_materials[i].remove(&sidx);
                        }
                    }
                }
                Some(Value::Integer(n)) if *n >= 0 => {
                    let sidx = *n as usize;
                    let valid_slot = match w.source[i] {
                        EntityGeometrySource::Model { asset_id, .. } => {
                            let reg = w.registry.borrow();
                            reg.models_by_id
                                .get(&asset_id)
                                .is_some_and(|a| sidx < a.model.materials.len().max(1))
                        }
                        _ => false,
                    };
                    if valid_slot {
                        if let Some(m) = mh {
                            if w.slot_materials[i].contains_key(&sidx)
                                || w.slot_materials[i].len() < MAX_ENTITY_SLOT_OVERRIDES
                            {
                                w.named_slot_materials[i]
                                    .retain(|_, (prev_idx, _)| *prev_idx != Some(sidx));
                                w.slot_materials[i].insert(sidx, m);
                            }
                        } else {
                            w.named_slot_materials[i]
                                .retain(|_, (prev_idx, _)| *prev_idx != Some(sidx));
                            w.slot_materials[i].remove(&sidx);
                        }
                    }
                }
                Some(Value::String(s)) => {
                    if let Ok(slot_name) = s.to_str(ctx)
                        && !slot_name.is_empty()
                        && slot_name.len() <= 256
                        && let EntityGeometrySource::Model { asset_id, .. } = w.source[i]
                    {
                        let resolved_idx = {
                            let reg = w.registry.borrow();
                            reg.models_by_id.get(&asset_id).and_then(|a| {
                                a.model
                                    .materials
                                    .iter()
                                    .position(|m| m.name.as_deref() == Some(slot_name.as_str()))
                            })
                        };
                        if let Some((Some(old_idx), old_m)) =
                            w.named_slot_materials[i].remove(&slot_name)
                            && w.slot_materials[i].get(&old_idx) == Some(&old_m)
                        {
                            w.slot_materials[i].remove(&old_idx);
                        }
                        if let Some(m) = mh {
                            let named_ok = w.named_slot_materials[i].contains_key(&slot_name)
                                || w.named_slot_materials[i].len() < MAX_ENTITY_SLOT_OVERRIDES;
                            let slot_ok = resolved_idx.is_none_or(|sidx| {
                                w.slot_materials[i].contains_key(&sidx)
                                    || w.slot_materials[i].len() < MAX_ENTITY_SLOT_OVERRIDES
                            });
                            if named_ok && slot_ok {
                                w.named_slot_materials[i].insert(slot_name, (resolved_idx, m));
                                if let Some(sidx) = resolved_idx {
                                    w.slot_materials[i].insert(sidx, m);
                                }
                            }
                        } else if let Some(sidx) = resolved_idx {
                            w.slot_materials[i].remove(&sidx);
                        }
                    }
                }
                _ => {}
            }
            w.dirty_render = true;
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_tint = Rc::clone(world);
    let k_tint = Rc::clone(keys);
    let set_tint_fn = vm
        .create_host_function("Entity3D.setTint", move |ctx| {
            let Some(h) = read_entity_handle_arg(ctx, 1, &k_tint) else {
                return Ok(0);
            };
            let Some(rgba) = extract_color_linear_rgba_arg(ctx, 2, &k_tint) else {
                return Ok(0);
            };
            let mut w = w_tint.borrow_mut();
            if w.entity_alive(h) {
                w.tint[h.slot as usize] = rgba;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_play = Rc::clone(world);
    let play_clip_fn = vm
        .create_function("Entity3D.playClip", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
                return Ok(());
            };
            let clip_name = val_string(ctx, args.0.get(1)).unwrap_or_default();
            let mut looping = true;
            let mut speed = 1.0f32;
            let mut start_time = 0.0f32;
            if let Some(Value::Table(opts)) = args.0.get(2) {
                if let Ok(Value::Boolean(b)) = opts.get::<_, Value>(ctx, "loop") {
                    looping = b;
                }
                if let Ok(n) = opts.get::<_, f64>(ctx, "speed")
                    && let Some(f) = finite_f32(n)
                {
                    speed = f;
                }
                if let Ok(n) = opts.get::<_, f64>(ctx, "time")
                    && let Some(f) = finite_f32(n)
                {
                    start_time = f.max(0.0);
                }
            }
            let mut w = w_play.borrow_mut();
            if !w.entity_alive(h) {
                return Ok(());
            }
            let i = h.slot as usize;
            let clip_index = match w.source[i] {
                EntityGeometrySource::Model { asset_id, .. } => {
                    let reg = w.registry.borrow();
                    reg.models_by_id
                        .get(&asset_id)
                        .and_then(|a| super::resolve_model_clip_index(&a.model, &clip_name))
                }
                _ => None,
            };
            let existing = w.anim_state[i].get_or_insert_with(EntityAnimState::default);
            existing.clip_name = Some(clip_name);
            existing.clip_index = clip_index;
            existing.time = start_time;
            existing.speed = speed;
            existing.looping = looping;
            existing.playing = clip_index.is_some();
            w.dirty_world[i] = true;
            w.dirty_transforms = true;
            w.dirty_render = true;
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_stop = Rc::clone(world);
    let stop_clip_fn = vm
        .create_function("Entity3D.stopClip", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
                return Ok(());
            };
            let mut w = w_stop.borrow_mut();
            if w.entity_alive(h)
                && let Some(anim) = w.anim_state[h.slot as usize].as_mut()
            {
                anim.playing = false;
                w.dirty_render = true;
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_ctime = Rc::clone(world);
    let set_clip_time_fn = vm
        .create_function("Entity3D.setClipTime", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
                return Ok(());
            };
            let Some(t) = val_f32(args.0.get(1)) else {
                return Ok(());
            };
            let mut w = w_ctime.borrow_mut();
            if w.entity_alive(h) {
                let i = h.slot as usize;
                let anim = w.anim_state[i].get_or_insert_with(EntityAnimState::default);
                anim.time = t.max(0.0);
                w.dirty_world[i] = true;
                w.dirty_transforms = true;
                w.dirty_render = true;
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_cspeed = Rc::clone(world);
    let set_clip_speed_fn = vm
        .create_function("Entity3D.setClipSpeed", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
                return Ok(());
            };
            let Some(s) = val_f32(args.0.get(1)) else {
                return Ok(());
            };
            let mut w = w_cspeed.borrow_mut();
            if w.entity_alive(h) {
                let i = h.slot as usize;
                let anim = w.anim_state[i].get_or_insert_with(EntityAnimState::default);
                anim.speed = s;
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_cdur = Rc::clone(world);
    let clip_dur_fn = vm
        .create_function("Entity3D.clipDuration", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
                return Ok(0.0f64);
            };
            let clip_name = val_string(ctx, args.0.get(1));
            let w = w_cdur.borrow();
            if !w.entity_alive(h) {
                return Ok(0.0);
            }
            let i = h.slot as usize;
            let EntityGeometrySource::Model { asset_id, .. } = w.source[i] else {
                return Ok(0.0);
            };
            let reg = w.registry.borrow();
            let Some(asset) = reg.models_by_id.get(&asset_id) else {
                return Ok(0.0);
            };
            let dur = if let Some(name) = clip_name {
                super::resolve_model_clip_index(&asset.model, &name)
                    .and_then(|ci| asset.model.animations.get(ci))
                    .map(|c| c.duration)
                    .unwrap_or(0.0)
            } else {
                w.anim_state[i]
                    .as_ref()
                    .and_then(|a| a.clip_index)
                    .and_then(|ci| asset.model.animations.get(ci))
                    .map(|c| c.duration)
                    .unwrap_or(0.0)
            };
            Ok(f64::from(dur))
        })
        .map_err(vm_init_err)?;

    let w_morph = Rc::clone(world);
    let set_morph_fn = vm
        .create_function("Entity3D.setMorphWeight", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
                return Ok(());
            };
            let Some(weight) = val_f32(args.0.get(2)) else {
                return Ok(());
            };
            let arg1_idx = match args.0.get(1) {
                Some(Value::Number(n)) if n.is_finite() && *n >= 0.0 => Some(*n as usize),
                Some(Value::Integer(n)) if *n >= 0 => Some(*n as usize),
                _ => None,
            };
            let arg1_name = match args.0.get(1) {
                Some(Value::String(_)) => val_string(ctx, args.0.get(1)),
                _ => None,
            };
            let mut w = w_morph.borrow_mut();
            if !w.entity_alive(h) {
                return Ok(());
            }
            let i = h.slot as usize;
            let ov = if let Some(idx) = arg1_idx {
                if idx >= nux_model3d::MAX_MORPH_TARGETS_PER_PRIMITIVE {
                    return Ok(());
                }
                nux_model3d::MorphWeightOverride::Index(idx, weight)
            } else if let Some(name) = arg1_name {
                if name.is_empty() || name.len() > 256 {
                    return Ok(());
                }
                nux_model3d::MorphWeightOverride::Named(name, weight)
            } else {
                return Ok(());
            };
            let anim = w.anim_state[i].get_or_insert_with(EntityAnimState::default);
            match &ov {
                nux_model3d::MorphWeightOverride::Index(idx, _) => {
                    anim.morph_overrides
                        .retain(|e| !matches!(e, nux_model3d::MorphWeightOverride::Index(k, _) if k == idx));
                }
                nux_model3d::MorphWeightOverride::Named(name, _) => {
                    anim.morph_overrides
                        .retain(|e| !matches!(e, nux_model3d::MorphWeightOverride::Named(n, _) if n == name));
                }
            }
            if anim.morph_overrides.len() >= nux_model3d::MAX_MORPH_TARGETS_PER_PRIMITIVE {
                return Ok(());
            }
            anim.morph_overrides.push(ov);
            w.dirty_world[i] = true;
            w.anim_bounds_dirty[i] = true;
            w.dirty_transforms = true;
            w.dirty_render = true;
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_brot = Rc::clone(world);
    let set_bone_rot_fn = vm
        .create_function("Entity3D.setBoneRotation", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
                return Ok(());
            };
            let Some(bone_name) = val_string(ctx, args.0.get(1)) else {
                return Ok(());
            };
            let Some(q) = args.0.get(2).and_then(|v| extract_quat(ctx, v)) else {
                return Ok(());
            };
            set_entity_bone_override(&mut w_brot.borrow_mut(), h, &bone_name, q);
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_beuler = Rc::clone(world);
    let set_bone_euler_fn = vm
        .create_function("Entity3D.setBoneEuler", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
                return Ok(());
            };
            let Some(bone_name) = val_string(ctx, args.0.get(1)) else {
                return Ok(());
            };
            let euler = if args.0.len() >= 5 {
                match (
                    val_f32(args.0.get(2)),
                    val_f32(args.0.get(3)),
                    val_f32(args.0.get(4)),
                ) {
                    (Some(rx), Some(ry), Some(rz)) => Some([rx, ry, rz]),
                    _ => None,
                }
            } else {
                args.0.get(2).and_then(|v| extract_vec3(ctx, v))
            };
            let Some([rx, ry, rz]) = euler else {
                return Ok(());
            };
            let q = quat::from_euler_yxz(rx, ry, rz);
            set_entity_bone_override(&mut w_beuler.borrow_mut(), h, &bone_name, q);
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_bclear = Rc::clone(world);
    let clear_bone_fn = vm
        .create_function(
            "Entity3D.clearBoneOverride",
            move |ctx, args: MultiValue| {
                let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
                    return Ok(());
                };
                let bone_name = val_string(ctx, args.0.get(1));
                let mut w = w_bclear.borrow_mut();
                if !w.entity_alive(h) {
                    return Ok(());
                }
                let i = h.slot as usize;
                let node_idx_opt = bone_name.as_deref().and_then(|name| {
                    if let EntityGeometrySource::Model { asset_id, .. } = w.source[i] {
                        let reg = w.registry.borrow();
                        reg.models_by_id
                            .get(&asset_id)
                            .and_then(|a| a.model.find_node_by_name(name))
                    } else {
                        None
                    }
                });
                if let Some(anim) = w.anim_state[i].as_mut() {
                    if let Some(name) = bone_name.as_deref() {
                        anim.named_bone_overrides.retain(|(n, _)| n != name);
                        if let Some(ni) = node_idx_opt {
                            anim.bone_overrides.retain(|(k, _)| *k != ni);
                        }
                    } else if args.0.get(1).is_none() || matches!(args.0.get(1), Some(Value::Nil)) {
                        anim.bone_overrides.clear();
                        anim.named_bone_overrides.clear();
                    }
                    w.dirty_world[i] = true;
                    w.dirty_transforms = true;
                    w.dirty_render = true;
                }
                Ok(())
            },
        )
        .map_err(vm_init_err)?;

    methods.set(vm, "alive", alive_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "destroy", destroy_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setParent", set_parent_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setPosition", set_pos_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "position", get_pos_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setRotation", set_rot_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "rotation", get_rot_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setEuler", set_euler_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setScale", set_scale_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "scale", get_scale_fn)
        .map_err(vm_init_err)?;
    methods.set(vm, "lookAt", look_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "worldPosition", wpos_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "worldMatrix", wmat_fn)
        .map_err(vm_init_err)?;
    methods.set(vm, "worldBounds", wb_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "setVisible", set_vis_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "visible", get_vis_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setCastShadow", set_cs_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setReceiveShadow", set_rs_fn)
        .map_err(vm_init_err)?;
    methods.set(vm, "setTag", set_tag_fn).map_err(vm_init_err)?;
    methods.set(vm, "tag", get_tag_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "setLayerMask", set_layer_fn.clone())
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setLayer", set_layer_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "layerMask", get_layer_fn.clone())
        .map_err(vm_init_err)?;
    methods
        .set(vm, "layer", get_layer_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setCollider", set_col_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setMaterial", set_mat_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setTint", set_tint_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "playClip", play_clip_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "stopClip", stop_clip_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setClipTime", set_clip_time_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setClipSpeed", set_clip_speed_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "clipDuration", clip_dur_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setMorphWeight", set_morph_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setBoneRotation", set_bone_rot_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setBoneEuler", set_bone_euler_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "clearBoneOverride", clear_bone_fn)
        .map_err(vm_init_err)?;

    mt.set(vm, "__index", methods).map_err(vm_init_err)?;
    mt.set(vm, "__eq", eq_fn).map_err(vm_init_err)?;
    Ok(mt)
}

fn set_entity_bone_override(w: &mut Scene3dWorld, h: Entity3dHandle, bone_name: &str, q: Quat) {
    if !w.entity_alive(h) {
        return;
    }
    let i = h.slot as usize;
    let node_idx = match w.source[i] {
        EntityGeometrySource::Model { asset_id, .. } => {
            let reg = w.registry.borrow();
            reg.models_by_id
                .get(&asset_id)
                .and_then(|a| a.model.find_node_by_name(bone_name))
        }
        _ => None,
    };
    let Some(ni) = node_idx else {
        return;
    };
    let anim = w.anim_state[i].get_or_insert_with(EntityAnimState::default);
    if let Some(slot) = anim.bone_overrides.iter_mut().find(|(k, _)| *k == ni) {
        slot.1 = q;
    } else {
        anim.bone_overrides.push((ni, q));
    }
    if let Some(slot) = anim
        .named_bone_overrides
        .iter_mut()
        .find(|(n, _)| n == bone_name)
    {
        slot.1 = q;
    } else {
        anim.named_bone_overrides.push((bone_name.to_owned(), q));
    }
    w.dirty_world[i] = true;
    w.dirty_transforms = true;
    w.dirty_render = true;
}

fn build_batch_metatable(
    vm: &mut Vm,
    world: &Rc<RefCell<Scene3dWorld>>,
    keys: &Rc<Scene3dKeys>,
) -> Result<Table, ScriptError> {
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;

    let w_sc = Rc::clone(world);
    let k_sc = Rc::clone(keys);
    let set_count_fn = vm
        .create_host_function("InstanceBatch3D.setCount", move |ctx| {
            let Some(h) = read_batch_handle_arg(ctx, 1, &k_sc) else {
                return Ok(0);
            };
            let count = arg_f64_finite(ctx, 2).unwrap_or(0.0).max(0.0) as usize;
            let mut w = w_sc.borrow_mut();
            if w.batch_alive(h) {
                let b = &mut w.batches[h.slot as usize];
                let clamped = count.min(b.max_count);
                if b.active_count != clamped {
                    b.active_count = clamped;
                    b.mark_mutated();
                    w.dirty_render = true;
                }
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_gc = Rc::clone(world);
    let k_gc = Rc::clone(keys);
    let get_count_fn = vm
        .create_host_function("InstanceBatch3D.count", move |ctx| {
            let count = read_batch_handle_arg(ctx, 1, &k_gc).map_or(0.0, |h| {
                let w = w_gc.borrow();
                if w.batch_alive(h) {
                    w.batches[h.slot as usize].active_count as f64
                } else {
                    0.0
                }
            });
            ctx.push(count)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_mc = Rc::clone(world);
    let k_mc = Rc::clone(keys);
    let max_count_fn = vm
        .create_host_function("InstanceBatch3D.maxCount", move |ctx| {
            let max_c = read_batch_handle_arg(ctx, 1, &k_mc).map_or(0.0, |h| {
                let w = w_mc.borrow();
                if w.batch_alive(h) {
                    w.batches[h.slot as usize].max_count as f64
                } else {
                    0.0
                }
            });
            ctx.push(max_c)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_st = Rc::clone(world);
    let k_st = Rc::clone(keys);
    let set_xform_fn = vm
        .create_host_function("InstanceBatch3D.setTransform", move |ctx| {
            let Some(h) = read_batch_handle_arg(ctx, 1, &k_st) else {
                return Ok(0);
            };
            let Some(idx_f) = arg_f64_finite(ctx, 2) else {
                return Err(host_err("InstanceBatch3D:setTransform invalid index"));
            };
            if idx_f < 0.0 {
                return Err(host_err("InstanceBatch3D:setTransform index out of bounds"));
            }
            let idx = idx_f as usize;
            let pos = extract_vec3_arg(ctx, 3, &k_st)
                .ok_or_else(|| host_err("InstanceBatch3D:setTransform expected finite pos"))?;
            let rot = if ctx.top() < 4 || ctx.arg_is_nil(4) {
                quat::IDENTITY
            } else {
                extract_quat_arg(ctx, 4, &k_st)
                    .or_else(|| {
                        extract_vec3_arg(ctx, 4, &k_st)
                            .map(|[rx, ry, rz]| quat::from_euler_yxz(rx, ry, rz))
                    })
                    .unwrap_or(quat::IDENTITY)
            };
            let scale = if ctx.top() < 5 || ctx.arg_is_nil(5) {
                [1.0; 3]
            } else {
                extract_scale_arg(ctx, 5, &k_st).unwrap_or([1.0; 3])
            };
            let m = model_math::trs(pos, rot, scale);
            let mut w = w_st.borrow_mut();
            if w.batch_alive(h) {
                w.batches[h.slot as usize]
                    .write_matrix(idx, &m)
                    .map_err(host_err)?;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_sm = Rc::clone(world);
    let k_sm = Rc::clone(keys);
    let set_mat_fn = vm
        .create_host_function("InstanceBatch3D.setMatrix", move |ctx| {
            let Some(h) = read_batch_handle_arg(ctx, 1, &k_sm) else {
                return Ok(0);
            };
            let Some(idx_f) = arg_f64_finite(ctx, 2) else {
                return Err(host_err("InstanceBatch3D:setMatrix invalid index"));
            };
            if idx_f < 0.0 {
                return Err(host_err("InstanceBatch3D:setMatrix index out of bounds"));
            }
            let m = extract_mat4_arg(ctx, 3)
                .ok_or_else(|| host_err("InstanceBatch3D:setMatrix expected finite Mat4"))?;
            let mut w = w_sm.borrow_mut();
            if w.batch_alive(h) {
                w.batches[h.slot as usize]
                    .write_matrix(idx_f as usize, &m)
                    .map_err(host_err)?;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_scol = Rc::clone(world);
    let k_scol = Rc::clone(keys);
    let set_color_fn = vm
        .create_host_function("InstanceBatch3D.setColor", move |ctx| {
            let Some(h) = read_batch_handle_arg(ctx, 1, &k_scol) else {
                return Ok(0);
            };
            let Some(idx_f) = arg_f64_finite(ctx, 2) else {
                return Err(host_err("InstanceBatch3D:setColor invalid index"));
            };
            if idx_f < 0.0 {
                return Err(host_err("InstanceBatch3D:setColor index out of bounds"));
            }
            let rgba = extract_color_linear_rgba_arg(ctx, 3, &k_scol)
                .ok_or_else(|| host_err("InstanceBatch3D:setColor expected Color"))?;
            let mut w = w_scol.borrow_mut();
            if w.batch_alive(h) {
                w.batches[h.slot as usize]
                    .write_color(idx_f as usize, rgba)
                    .map_err(host_err)?;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_scust = Rc::clone(world);
    let k_scust = Rc::clone(keys);
    let set_custom_fn = vm
        .create_host_function("InstanceBatch3D.setCustom", move |ctx| {
            let Some(h) = read_batch_handle_arg(ctx, 1, &k_scust) else {
                return Ok(0);
            };
            let Some(idx_f) = arg_f64_finite(ctx, 2) else {
                return Err(host_err("InstanceBatch3D:setCustom invalid index"));
            };
            if idx_f < 0.0 {
                return Err(host_err("InstanceBatch3D:setCustom index out of bounds"));
            }
            let x = arg_f32(ctx, 3).unwrap_or(0.0);
            let y = arg_f32(ctx, 4).unwrap_or(0.0);
            let z = arg_f32(ctx, 5).unwrap_or(0.0);
            let w_val = arg_f32(ctx, 6).unwrap_or(0.0);
            let mut w = w_scust.borrow_mut();
            if w.batch_alive(h) {
                w.batches[h.slot as usize]
                    .write_custom(idx_f as usize, [x, y, z, w_val])
                    .map_err(host_err)?;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_wb = Rc::clone(world);
    let k_wb = Rc::clone(keys);
    let write_buf_fn = vm
        .create_host_function("InstanceBatch3D.writeBuffer", move |ctx| {
            let Some(h) = read_batch_handle_arg(ctx, 1, &k_wb) else {
                return Ok(0);
            };
            let count = arg_f64_finite(ctx, 3)
                .ok_or_else(|| host_err("InstanceBatch3D:writeBuffer expected count"))?;
            if count < 0.0 {
                return Err(host_err(
                    "InstanceBatch3D:writeBuffer count cannot be negative",
                ));
            }
            let count = count as usize;
            let stride = SCENE3D_INSTANCE_STRIDE as usize;
            let required = count
                .checked_mul(stride)
                .ok_or_else(|| host_err("InstanceBatch3D:writeBuffer byte count overflow"))?;
            match ctx.with_buffer_arg(2, |bytes| {
                let max_count = {
                    let w = w_wb.borrow();
                    if !w.batch_alive(h) {
                        return Ok(());
                    }
                    w.batches[h.slot as usize].max_count
                };
                if count > max_count {
                    return Err(host_err(format!(
                        "InstanceBatch3D:writeBuffer count {count} exceeds maxCount {max_count}"
                    )));
                }
                let buf_len = bytes.len();
                if buf_len < required {
                    return Err(host_err(format!(
                        "InstanceBatch3D:writeBuffer buffer too small ({buf_len} < {required})"
                    )));
                }
                let slice = &bytes[..required];
                // Validate every float in the copied prefix is finite!
                for chunk in slice.chunks_exact(4) {
                    let f = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    if !f.is_finite() {
                        return Err(host_err(
                            "InstanceBatch3D:writeBuffer contains non-finite float",
                        ));
                    }
                }
                let mut w = w_wb.borrow_mut();
                if w.batch_alive(h) {
                    let b = &mut w.batches[h.slot as usize];
                    if count > b.max_count {
                        return Err(host_err(format!(
                            "InstanceBatch3D:writeBuffer count {count} exceeds maxCount {}",
                            b.max_count
                        )));
                    }
                    b.data[..required].copy_from_slice(slice);
                    b.active_count = count;
                    b.mark_mutated();
                    w.dirty_render = true;
                }
                Ok(())
            }) {
                Some(res) => res?,
                None => return Err(host_err("InstanceBatch3D:writeBuffer expected Luau buffer")),
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_smat = Rc::clone(world);
    let k_smat = Rc::clone(keys);
    let set_material_fn = vm
        .create_host_function("InstanceBatch3D.setMaterial", move |ctx| {
            let Some(h) = read_batch_handle_arg(ctx, 1, &k_smat) else {
                return Ok(0);
            };
            let mh = if ctx.top() < 2 || ctx.arg_is_nil(2) {
                None
            } else {
                read_material_handle_arg(ctx, 2, &k_smat)
            };
            let mut w = w_smat.borrow_mut();
            if w.batch_alive(h) {
                w.batches[h.slot as usize].material = mh;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_svis = Rc::clone(world);
    let k_svis = Rc::clone(keys);
    let set_vis_fn = vm
        .create_host_function("InstanceBatch3D.setVisible", move |ctx| {
            let Some(h) = read_batch_handle_arg(ctx, 1, &k_svis) else {
                return Ok(0);
            };
            let vis = ctx.arg_bool(2).unwrap_or(true);
            let mut w = w_svis.borrow_mut();
            if w.batch_alive(h) {
                w.batches[h.slot as usize].visible = vis;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_scs = Rc::clone(world);
    let k_scs = Rc::clone(keys);
    let set_cs_fn = vm
        .create_host_function("InstanceBatch3D.setCastShadow", move |ctx| {
            let Some(h) = read_batch_handle_arg(ctx, 1, &k_scs) else {
                return Ok(0);
            };
            let cs = ctx.arg_bool(2).unwrap_or(true);
            let mut w = w_scs.borrow_mut();
            if w.batch_alive(h) {
                w.batches[h.slot as usize].cast_shadow = cs;
                w.dirty_render = true;
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_dest = Rc::clone(world);
    let destroy_fn = vm
        .create_function("InstanceBatch3D.destroy", move |ctx, args: MultiValue| {
            if let Some(h) = args.0.first().and_then(|v| read_batch_handle(ctx, v)) {
                w_dest.borrow_mut().destroy_batch(h);
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    methods
        .set(vm, "setCount", set_count_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "count", get_count_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "maxCount", max_count_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setTransform", set_xform_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setMatrix", set_mat_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setColor", set_color_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setCustom", set_custom_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "writeBuffer", write_buf_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setMaterial", set_material_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setVisible", set_vis_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setCastShadow", set_cs_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "destroy", destroy_fn)
        .map_err(vm_init_err)?;
    mt.set(vm, "__index", methods).map_err(vm_init_err)?;
    Ok(mt)
}

fn build_light_metatable(
    vm: &mut Vm,
    world: &Rc<RefCell<Scene3dWorld>>,
) -> Result<Table, ScriptError> {
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;

    let w_pos = Rc::clone(world);
    let set_pos = vm
        .create_function("Light3D.setPosition", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
                return Ok(());
            };
            let Some(p) = args.0.get(1).and_then(|v| extract_vec3(ctx, v)) else {
                return Ok(());
            };
            let mut w = w_pos.borrow_mut();
            if w.light_alive(h) {
                w.lights[h.slot as usize].position = p;
                w.dirty_render = true;
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_dir = Rc::clone(world);
    let set_dir = vm
        .create_function("Light3D.setDirection", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
                return Ok(());
            };
            let Some(d) = args.0.get(1).and_then(|v| extract_vec3(ctx, v)) else {
                return Ok(());
            };
            let mut w = w_dir.borrow_mut();
            if w.light_alive(h) {
                w.lights[h.slot as usize].direction = d;
                w.dirty_render = true;
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_col = Rc::clone(world);
    let set_col = vm
        .create_function("Light3D.setColor", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
                return Ok(());
            };
            let Some(rgb) = args.0.get(1).and_then(|v| extract_color_linear_rgb(ctx, v)) else {
                return Ok(());
            };
            let mut w = w_col.borrow_mut();
            if w.light_alive(h) {
                w.lights[h.slot as usize].color = rgb;
                w.dirty_render = true;
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_int = Rc::clone(world);
    let set_int = vm
        .create_function("Light3D.setIntensity", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
                return Ok(());
            };
            let Some(v) = val_f32(args.0.get(1)) else {
                return Ok(());
            };
            let mut w = w_int.borrow_mut();
            if w.light_alive(h) {
                w.lights[h.slot as usize].intensity = v.max(0.0);
                w.dirty_render = true;
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_rng = Rc::clone(world);
    let set_rng = vm
        .create_function("Light3D.setRange", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
                return Ok(());
            };
            let Some(v) = val_f32(args.0.get(1)) else {
                return Ok(());
            };
            let mut w = w_rng.borrow_mut();
            if w.light_alive(h) {
                w.lights[h.slot as usize].range = v.max(0.01);
                w.dirty_render = true;
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_ang = Rc::clone(world);
    let set_ang = vm
        .create_function("Light3D.setAngles", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
                return Ok(());
            };
            let inner = val_f32(args.0.get(1)).unwrap_or(20.0).clamp(0.1, 89.0);
            let outer = val_f32(args.0.get(2)).unwrap_or(35.0).clamp(inner, 89.5);
            let mut w = w_ang.borrow_mut();
            if w.light_alive(h) {
                let l = &mut w.lights[h.slot as usize];
                l.inner_angle_deg = inner;
                l.outer_angle_deg = outer;
                w.dirty_render = true;
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_cs = Rc::clone(world);
    let set_cs = vm
        .create_function("Light3D.setCastShadow", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
                return Ok(());
            };
            let v = val_bool(args.0.get(1)).unwrap_or(false);
            let mut w = w_cs.borrow_mut();
            if w.light_alive(h) {
                w.lights[h.slot as usize].cast_shadow = v;
                w.dirty_render = true;
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_en = Rc::clone(world);
    let set_en = vm
        .create_function("Light3D.setEnabled", move |ctx, args: MultiValue| {
            let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
                return Ok(());
            };
            let v = val_bool(args.0.get(1)).unwrap_or(true);
            let mut w = w_en.borrow_mut();
            if w.light_alive(h) {
                w.lights[h.slot as usize].enabled = v;
                w.dirty_render = true;
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_dest = Rc::clone(world);
    let dest = vm
        .create_function("Light3D.destroy", move |ctx, args: MultiValue| {
            if let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) {
                w_dest.borrow_mut().destroy_light(h);
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    methods
        .set(vm, "setPosition", set_pos)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setDirection", set_dir)
        .map_err(vm_init_err)?;
    methods.set(vm, "setColor", set_col).map_err(vm_init_err)?;
    methods
        .set(vm, "setIntensity", set_int)
        .map_err(vm_init_err)?;
    methods.set(vm, "setRange", set_rng).map_err(vm_init_err)?;
    methods.set(vm, "setAngles", set_ang).map_err(vm_init_err)?;
    methods
        .set(vm, "setCastShadow", set_cs)
        .map_err(vm_init_err)?;
    methods.set(vm, "setEnabled", set_en).map_err(vm_init_err)?;
    methods.set(vm, "destroy", dest).map_err(vm_init_err)?;
    mt.set(vm, "__index", methods).map_err(vm_init_err)?;
    Ok(mt)
}

fn build_model_asset_metatable(
    vm: &mut Vm,
    world: &Rc<RefCell<Scene3dWorld>>,
) -> Result<Table, ScriptError> {
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;

    let w_clips = Rc::clone(world);
    let clips_fn = vm
        .create_function("ModelAsset3D.clips", move |ctx, args: MultiValue| {
            let out = ctx.create_table().map_err(HostError::from)?;
            let Some(Value::Table(t)) = args.0.first() else {
                return Ok(Value::Table(out));
            };
            let Ok(aid) = t.get::<_, f64>(ctx, "_asset_id") else {
                return Ok(Value::Table(out));
            };
            let names: Vec<String> = {
                let w = w_clips.borrow();
                let reg = w.registry.borrow();
                reg.models_by_id
                    .get(&(aid as u32))
                    .map(|a| {
                        a.model
                            .animations
                            .iter()
                            .enumerate()
                            .map(|(i, c)| c.name.clone().unwrap_or_else(|| format!("clip_{i}")))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            for (i, name) in names.into_iter().enumerate() {
                out.set(ctx, (i + 1) as i64, name.as_str())
                    .map_err(HostError::from)?;
            }
            Ok(Value::Table(out))
        })
        .map_err(vm_init_err)?;

    let w_bones = Rc::clone(world);
    let bones_fn = vm
        .create_function("ModelAsset3D.bones", move |ctx, args: MultiValue| {
            let out = ctx.create_table().map_err(HostError::from)?;
            let Some(Value::Table(t)) = args.0.first() else {
                return Ok(Value::Table(out));
            };
            let Ok(aid) = t.get::<_, f64>(ctx, "_asset_id") else {
                return Ok(Value::Table(out));
            };
            let names: Vec<String> = {
                let w = w_bones.borrow();
                let reg = w.registry.borrow();
                reg.models_by_id
                    .get(&(aid as u32))
                    .map(|a| a.model.bone_names())
                    .unwrap_or_default()
            };
            for (i, name) in names.into_iter().enumerate() {
                out.set(ctx, (i + 1) as i64, name.as_str())
                    .map_err(HostError::from)?;
            }
            Ok(Value::Table(out))
        })
        .map_err(vm_init_err)?;

    let w_morphs = Rc::clone(world);
    let morphs_fn = vm
        .create_function("ModelAsset3D.morphCount", move |ctx, args: MultiValue| {
            let Some(Value::Table(t)) = args.0.first() else {
                return Ok(0.0f64);
            };
            let Ok(aid) = t.get::<_, f64>(ctx, "_asset_id") else {
                return Ok(0.0f64);
            };
            let count = {
                let w = w_morphs.borrow();
                let reg = w.registry.borrow();
                reg.models_by_id
                    .get(&(aid as u32))
                    .and_then(|a| {
                        a.model
                            .morph_target_counts()
                            .into_iter()
                            .map(|(_, c)| c)
                            .max()
                    })
                    .unwrap_or(0)
            };
            Ok(count as f64)
        })
        .map_err(vm_init_err)?;

    let w_bounds = Rc::clone(world);
    let bounds_fn = vm
        .create_function("ModelAsset3D.bounds", move |ctx, args: MultiValue| {
            let Some(Value::Table(t)) = args.0.first() else {
                let b = make_bounds_table(ctx, [0.0; 3], [0.0; 3]).map_err(HostError::from)?;
                return Ok(Value::Table(b));
            };
            let aid = t.get::<_, f64>(ctx, "_asset_id").ok().map(|v| v as u32);
            let (bmin, bmax) = aid
                .and_then(|id| {
                    let w = w_bounds.borrow();
                    let reg = w.registry.borrow();
                    reg.models_by_id
                        .get(&id)
                        .map(|a| (a.model.bounds.min, a.model.bounds.max))
                })
                .unwrap_or(([0.0; 3], [0.0; 3]));
            let b = make_bounds_table(ctx, bmin, bmax).map_err(HostError::from)?;
            Ok(Value::Table(b))
        })
        .map_err(vm_init_err)?;

    methods.set(vm, "clips", clips_fn).map_err(vm_init_err)?;
    methods.set(vm, "bones", bones_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "morphCount", morphs_fn)
        .map_err(vm_init_err)?;
    methods.set(vm, "bounds", bounds_fn).map_err(vm_init_err)?;
    mt.set(vm, "__index", methods).map_err(vm_init_err)?;
    Ok(mt)
}

fn build_audio_metatable(
    vm: &mut Vm,
    world: &Rc<RefCell<Scene3dWorld>>,
) -> Result<Table, ScriptError> {
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;

    let w_play = Rc::clone(world);
    let play_fn = vm
        .create_function("AudioClip.play", move |ctx, args: MultiValue| {
            let Some(Value::Table(t)) = args.0.first() else {
                return Ok(());
            };
            let Some(path) = t.get::<_, Option<String>>(ctx, "_path").ok().flatten() else {
                return Ok(());
            };
            let mut volume = 1.0f32;
            let mut pitch = 1.0f32;
            let mut looping = false;
            if let Some(Value::Table(opts)) = args.0.get(1) {
                if let Ok(v) = opts.get::<_, f64>(ctx, "volume")
                    && let Some(f) = finite_f32(v)
                {
                    volume = f.clamp(0.0, 2.0);
                }
                if let Ok(v) = opts.get::<_, f64>(ctx, "pitch")
                    && let Some(f) = finite_f32(v)
                {
                    pitch = f.clamp(0.1, 4.0);
                }
                if let Ok(Value::Boolean(b)) = opts.get::<_, Value>(ctx, "loop") {
                    looping = b;
                }
            }
            let mut w = w_play.borrow_mut();
            let node = w.owner_node;
            let owner_id = w.audio_owner_id;
            w.queue_audio(Scene3dAudioCommand {
                node,
                owner_id,
                path,
                stop: false,
                volume,
                pitch,
                looping,
            })
            .map_err(host_err)?;
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_stop = Rc::clone(world);
    let stop_fn = vm
        .create_function("AudioClip.stop", move |ctx, args: MultiValue| {
            let Some(Value::Table(t)) = args.0.first() else {
                return Ok(());
            };
            let Some(path) = t.get::<_, Option<String>>(ctx, "_path").ok().flatten() else {
                return Ok(());
            };
            let mut w = w_stop.borrow_mut();
            let node = w.owner_node;
            let owner_id = w.audio_owner_id;
            w.queue_audio(Scene3dAudioCommand {
                node,
                owner_id,
                path,
                stop: true,
                volume: 0.0,
                pitch: 1.0,
                looping: false,
            })
            .map_err(host_err)?;
            Ok(())
        })
        .map_err(vm_init_err)?;

    methods.set(vm, "play", play_fn).map_err(vm_init_err)?;
    methods.set(vm, "stop", stop_fn).map_err(vm_init_err)?;
    mt.set(vm, "__index", methods).map_err(vm_init_err)?;
    Ok(mt)
}

// =========================================================================
// Camera3D and Scene3D objects
// =========================================================================

fn build_camera_table(
    vm: &mut Vm,
    world: &Rc<RefCell<Scene3dWorld>>,
    mts: &Scene3dMetatables,
) -> Result<Table, ScriptError> {
    let cam = vm.create_table().map_err(vm_init_err)?;
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;

    let w_persp = Rc::clone(world);
    let persp_fn = vm
        .create_host_function("Camera3D.perspective", move |ctx| {
            let fov = arg_f32(ctx, 2).unwrap_or(40.0).clamp(1.0, 175.0);
            let near = arg_f32(ctx, 3).unwrap_or(0.05).max(1e-4);
            let far = arg_f32(ctx, 4).unwrap_or(200.0).max(near + 0.01);
            let mut w = w_persp.borrow_mut();
            w.camera.projection = CameraProjection::Perspective {
                fov_deg: fov,
                near,
                far,
            };
            w.dirty_render = true;
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_ortho = Rc::clone(world);
    let ortho_fn = vm
        .create_host_function("Camera3D.ortho", move |ctx| {
            let height = arg_f32(ctx, 2).unwrap_or(10.0).max(1e-3);
            let near = arg_f32(ctx, 3).unwrap_or(0.05).max(1e-4);
            let far = arg_f32(ctx, 4).unwrap_or(200.0).max(near + 0.01);
            let mut w = w_ortho.borrow_mut();
            w.camera.projection = CameraProjection::Ortho { height, near, far };
            w.dirty_render = true;
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_spos = Rc::clone(world);
    let k_spos = Rc::clone(&mts.keys);
    let set_pos_fn = vm
        .create_host_function("Camera3D.setPosition", move |ctx| {
            let pos = if ctx.top() >= 4 {
                match (arg_f32(ctx, 2), arg_f32(ctx, 3), arg_f32(ctx, 4)) {
                    (Some(x), Some(y), Some(z)) => Some([x, y, z]),
                    _ => None,
                }
            } else {
                extract_vec3_arg(ctx, 2, &k_spos)
            };
            let Some(pos) = pos else {
                return Ok(0);
            };
            let mut w = w_spos.borrow_mut();
            w.camera.position = pos;
            w.dirty_render = true;
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_gpos = Rc::clone(world);
    let get_pos_fn = vm
        .create_host_function("Camera3D.position", move |ctx| {
            ctx.push(Value::Vector(w_gpos.borrow().camera.position))?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_srot = Rc::clone(world);
    let k_srot = Rc::clone(&mts.keys);
    let set_rot_fn = vm
        .create_host_function("Camera3D.setRotation", move |ctx| {
            let Some(q) = extract_quat_arg(ctx, 2, &k_srot) else {
                return Ok(0);
            };
            let mut w = w_srot.borrow_mut();
            w.camera.rotation = q;
            w.dirty_render = true;
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_grot = Rc::clone(world);
    let qmt_c = mts.quat_mt.clone();
    let k_grot = Rc::clone(&mts.keys);
    let get_rot_fn = vm
        .create_host_function("Camera3D.rotation", move |ctx| {
            let q = w_grot.borrow().camera.rotation;
            push_quat(ctx, q, &k_grot, &qmt_c)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_look = Rc::clone(world);
    let k_look = Rc::clone(&mts.keys);
    let look_at_fn = vm
        .create_host_function("Camera3D.lookAt", move |ctx| {
            let Some(target) = extract_vec3_arg(ctx, 2, &k_look) else {
                return Ok(0);
            };
            let up = extract_vec3_arg(ctx, 3, &k_look).unwrap_or([0.0, 1.0, 0.0]);
            let mut w = w_look.borrow_mut();
            let pos = w.camera.position;
            let fwd = [target[0] - pos[0], target[1] - pos[1], target[2] - pos[2]];
            w.camera.rotation = quat::look_rotation(fwd, up);
            w.dirty_render = true;
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_ray = Rc::clone(world);
    let k_ray = Rc::clone(&mts.keys);
    let screen_to_ray_fn = vm
        .create_host_function("Camera3D.screenToRay", move |ctx| {
            let x = arg_f32(ctx, 2).unwrap_or(0.0);
            let y = arg_f32(ctx, 3).unwrap_or(0.0);
            let (origin, dir) = {
                let w = w_ray.borrow();
                let vw = w.width.max(1.0);
                let vh = w.height.max(1.0);
                let vp = w.camera.view_proj(vw / vh);
                spatial::invert_mat4(&vp)
                    .and_then(|inv_vp| spatial::screen_to_ray(x, y, vw, vh, &inv_vp))
                    .unwrap_or((w.camera.position, [0.0, 0.0, -1.0]))
            };
            ctx.push_table_fields(
                &[
                    (&k_ray.origin, Value::Vector(origin)),
                    (&k_ray.dir, Value::Vector(dir)),
                ],
                None,
            )?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let w_proj = Rc::clone(world);
    let k_proj = Rc::clone(&mts.keys);
    let world_to_screen_fn = vm
        .create_host_function("Camera3D.worldToScreen", move |ctx| {
            let pos = extract_vec3_arg(ctx, 2, &k_proj).unwrap_or([0.0; 3]);
            let (sx, sy, depth, visible) = {
                let w = w_proj.borrow();
                let vw = w.width.max(1.0);
                let vh = w.height.max(1.0);
                let vp = w.camera.view_proj(vw / vh);
                let ([px, py], d, vis) = spatial::world_to_screen(pos, vw, vh, &vp);
                (px, py, d, vis)
            };
            ctx.push_table_fields(
                &[
                    (&k_proj.x, Value::Number(f64::from(sx))),
                    (&k_proj.y, Value::Number(f64::from(sy))),
                    (&k_proj.depth, Value::Number(f64::from(depth))),
                    (&k_proj.visible, Value::Boolean(visible)),
                ],
                None,
            )?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    methods
        .set(vm, "perspective", persp_fn)
        .map_err(vm_init_err)?;
    methods.set(vm, "ortho", ortho_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "setPosition", set_pos_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "position", get_pos_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setRotation", set_rot_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "rotation", get_rot_fn)
        .map_err(vm_init_err)?;
    methods.set(vm, "lookAt", look_at_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "screenToRay", screen_to_ray_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "worldToScreen", world_to_screen_fn)
        .map_err(vm_init_err)?;

    mt.set(vm, "__index", methods).map_err(vm_init_err)?;
    cam.set_metatable(vm, Some(&mt)).map_err(vm_init_err)?;
    Ok(cam)
}

struct Scene3dReceiverMarker;

fn is_scene3d_receiver(ctx: &mut HostCtx<'_>, index: isize) -> bool {
    if (ctx.top() as isize) < index {
        return false;
    }
    let Ok(Value::Table(t)) = ctx.value(index) else {
        return false;
    };
    let Ok(Some(mt)) = t.metatable(ctx) else {
        return false;
    };
    match mt.raw_get::<_, Value>(ctx, "__nux_scene3d") {
        Ok(Value::UserData(ud)) => ud.is::<Scene3dReceiverMarker>(ctx).unwrap_or(false),
        _ => false,
    }
}

fn build_scene_table(
    vm: &mut Vm,
    world: &Rc<RefCell<Scene3dWorld>>,
    mts: &Scene3dMetatables,
    camera_table: &Table,
) -> Result<Table, ScriptError> {
    let scene = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;

    let w_model = Rc::clone(world);
    let mmt_model = mts.model_asset_mt.clone();
    let model_fn = vm
        .create_function("Scene3D.model", move |ctx, args: MultiValue| {
            let Some(path) = val_string(ctx, args.0.get(1)) else {
                return Err(host_err("scene:model expected asset path string"));
            };
            let asset_ref = crate::script::ScriptAssetRef::Name(path.clone());
            let aid = {
                let w = w_model.borrow();
                let reg = w.registry.borrow();
                reg.resolve_model(&asset_ref)
            };
            let Some(asset_id) = aid else {
                w_model.borrow_mut().record_missing_model(&asset_ref);
                return Err(host_err(format!("unknown Model3d asset '{path}'")));
            };
            let t = make_model_asset_table(ctx, asset_id, &path, &mmt_model)
                .map_err(HostError::from)?;
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    let w_mat = Rc::clone(world);
    let mat_mt = mts.material_mt.clone();
    let material_fn = vm
        .create_function("Scene3D.material", move |ctx, args: MultiValue| {
            let Some(path) = val_string(ctx, args.0.get(1)) else {
                return Err(host_err("scene:material expected shader path string"));
            };
            let asset_ref = crate::script::ScriptAssetRef::Name(path);
            let h = w_mat
                .borrow_mut()
                .create_material(&asset_ref)
                .map_err(host_err)?;
            let t = make_material_handle_table(ctx, h, &mat_mt).map_err(HostError::from)?;
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    let imt = mts.image_asset_mt.clone();
    let image_fn = vm
        .create_function("Scene3D.image", move |ctx, args: MultiValue| {
            let Some(path) = val_string(ctx, args.0.get(1)) else {
                return Err(host_err("scene:image expected asset path string"));
            };
            let t = make_image_asset_table(ctx, "image", None, &path, None, &imt)
                .map_err(HostError::from)?;
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    let amt = mts.audio_mt.clone();
    let audio_fn = vm
        .create_function("Scene3D.audio", move |ctx, args: MultiValue| {
            let Some(path) = val_string(ctx, args.0.get(1)) else {
                return Err(host_err("scene:audio expected asset path string"));
            };
            let t = make_audio_clip_table(ctx, &path, &amt).map_err(HostError::from)?;
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    let w_spawn = Rc::clone(world);
    let emt_spawn = mts.entity_mt.clone();
    let spawn_fn = vm
        .create_function("Scene3D.spawn", move |ctx, args: MultiValue| {
            // Support `scene:spawn()`, `scene:spawn(opts)`, `scene:spawn(source)`, `scene:spawn(source, opts)`
            let (source_val, opts_val) = match (args.0.get(1), args.0.get(2)) {
                (Some(Value::Table(t)), None) => {
                    let is_src = matches!(
                        t.get::<_, Option<String>>(ctx, "_kind")
                            .ok()
                            .flatten()
                            .as_deref(),
                        Some("model" | "mesh")
                    );
                    if is_src {
                        (args.0.get(1), None)
                    } else {
                        (None, args.0.get(1))
                    }
                }
                (src, opts) => (src, opts),
            };
            let mut normalize = false;
            if let Some(Value::Table(opts)) = opts_val
                && let Ok(Value::Boolean(b)) = opts.get::<_, Value>(ctx, "normalize")
            {
                normalize = b;
            }
            let source = read_geometry_source(ctx, source_val, normalize);
            let h = w_spawn
                .borrow_mut()
                .spawn_entity(source)
                .map_err(host_err)?;

            if let Some(Value::Table(opts)) = opts_val {
                let mut parent_to_set: Option<Entity3dHandle> = None;
                let pos_opt = opts
                    .get::<_, Value>(ctx, "position")
                    .ok()
                    .and_then(|v| extract_vec3(ctx, &v));
                let rot_opt = opts
                    .get::<_, Value>(ctx, "rotation")
                    .ok()
                    .and_then(|v| extract_quat(ctx, &v));
                let euler_opt = opts
                    .get::<_, Value>(ctx, "euler")
                    .ok()
                    .and_then(|v| extract_vec3(ctx, &v));
                let scale_opt = opts
                    .get::<_, Value>(ctx, "scale")
                    .ok()
                    .and_then(|v| extract_scale(ctx, &v));
                let mat_opt = opts
                    .get::<_, Value>(ctx, "material")
                    .ok()
                    .and_then(|v| read_material_handle(ctx, &v));
                let tint_opt = opts
                    .get::<_, Value>(ctx, "tint")
                    .ok()
                    .and_then(|v| extract_color_linear_rgba(ctx, &v));
                let vis_opt = opts
                    .get::<_, Value>(ctx, "visible")
                    .ok()
                    .and_then(|v| match v {
                        Value::Boolean(b) => Some(b),
                        _ => None,
                    });
                let cs_opt = opts
                    .get::<_, Value>(ctx, "castShadow")
                    .ok()
                    .and_then(|v| match v {
                        Value::Boolean(b) => Some(b),
                        _ => None,
                    });
                let rs_opt =
                    opts.get::<_, Value>(ctx, "receiveShadow")
                        .ok()
                        .and_then(|v| match v {
                            Value::Boolean(b) => Some(b),
                            _ => None,
                        });
                let col_opt = opts
                    .get::<_, Option<String>>(ctx, "collider")
                    .ok()
                    .flatten();
                let layer_opt = opts
                    .get::<_, Value>(ctx, "layerMask")
                    .ok()
                    .and_then(|v| val_f64(Some(&v)))
                    .or_else(|| {
                        opts.get::<_, Value>(ctx, "layer")
                            .ok()
                            .and_then(|v| val_f64(Some(&v)))
                    });
                let tag_opt = opts.get::<_, Option<String>>(ctx, "tag").ok().flatten();
                if let Ok(pv) = opts.get::<_, Value>(ctx, "parent") {
                    parent_to_set = read_entity_handle(ctx, &pv);
                }

                {
                    let mut w = w_spawn.borrow_mut();
                    let i = h.slot as usize;
                    if let Some(p) = pos_opt {
                        w.local_pos[i] = p;
                    }
                    if let Some(q) = rot_opt {
                        w.local_rot[i] = q;
                    } else if let Some([rx, ry, rz]) = euler_opt {
                        w.local_rot[i] = quat::from_euler_yxz(rx, ry, rz);
                    }
                    if let Some(s) = scale_opt {
                        w.local_scale[i] = s;
                    }
                    if let Some(m) = mat_opt {
                        w.default_material[i] = Some(m);
                    }
                    if let Some(c) = tint_opt {
                        w.tint[i] = c;
                    }
                    if let Some(v) = vis_opt {
                        w.visible[i] = v;
                    }
                    if let Some(cs) = cs_opt {
                        w.cast_shadow[i] = cs;
                    }
                    if let Some(rs) = rs_opt {
                        w.receive_shadow[i] = rs;
                    }
                    if let Some(col) = col_opt {
                        w.collider[i] = match col.as_str() {
                            "none" => ColliderKind::None,
                            "sphere" => ColliderKind::Sphere,
                            "mesh" => ColliderKind::Mesh,
                            _ => ColliderKind::Aabb,
                        };
                    }
                    if let Some(mask) = layer_opt {
                        w.layer_mask[i] = mask as u32;
                    }
                    if let Some(tag) = tag_opt
                        && let Err(err) = w.set_entity_tag(h, tag)
                    {
                        w.destroy_entity(h);
                        return Err(host_err(err));
                    }
                    w.dirty_world[i] = true;
                    w.dirty_transforms = true;
                    w.dirty_render = true;
                }
                if let Some(parent) = parent_to_set {
                    let mut w = w_spawn.borrow_mut();
                    if let Err(err) = w.set_entity_parent(h, Some(parent)) {
                        w.destroy_entity(h);
                        return Err(host_err(err));
                    }
                }
            }

            let t = make_entity_handle_table(ctx, h, &emt_spawn).map_err(HostError::from)?;
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    let w_batch = Rc::clone(world);
    let bmt_spawn = mts.batch_mt.clone();
    let spawn_batch_fn = vm
        .create_function("Scene3D.spawnBatch", move |ctx, args: MultiValue| {
            let source = read_geometry_source(ctx, args.0.get(1), false);
            if matches!(source, EntityGeometrySource::Empty) {
                return Err(host_err("scene:spawnBatch expected ModelAsset3D or Mesh3D"));
            }
            let max_count = val_f64(args.0.get(2))
                .ok_or_else(|| host_err("scene:spawnBatch expected maxCount"))?;
            if max_count <= 0.0 {
                return Err(host_err("scene:spawnBatch maxCount must be positive"));
            }
            let mut mat = None;
            let mut cast_shadow = true;
            let mut visible = true;
            if let Some(opt_val) = args.0.get(3) {
                if let Some(mh) = read_material_handle(ctx, opt_val) {
                    mat = Some(mh);
                } else if let Value::Table(opts) = opt_val {
                    if let Ok(mv) = opts.get::<_, Value>(ctx, "material") {
                        mat = read_material_handle(ctx, &mv);
                    }
                    if let Ok(Value::Boolean(b)) = opts.get::<_, Value>(ctx, "castShadow") {
                        cast_shadow = b;
                    }
                    if let Ok(Value::Boolean(b)) = opts.get::<_, Value>(ctx, "visible") {
                        visible = b;
                    }
                }
            }
            let h = {
                let mut w = w_batch.borrow_mut();
                let h = w
                    .spawn_batch(source, max_count as usize, mat)
                    .map_err(host_err)?;
                w.batches[h.slot as usize].cast_shadow = cast_shadow;
                w.batches[h.slot as usize].visible = visible;
                h
            };
            let t = make_batch_handle_table(ctx, h, &bmt_spawn).map_err(HostError::from)?;
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    let w_light = Rc::clone(world);
    let lmt = mts.light_mt.clone();
    let add_light_fn = vm
        .create_function("Scene3D.addLight", move |ctx, args: MultiValue| {
            let mut entry = Light3dEntry {
                generation: 1,
                alive: true,
                enabled: true,
                kind: Light3dKind::Directional,
                position: [0.0, 5.0, 5.0],
                direction: [-0.5, -1.0, -0.4],
                color: [1.0, 1.0, 1.0],
                intensity: 2.0,
                range: 20.0,
                inner_angle_deg: 20.0,
                outer_angle_deg: 35.0,
                cast_shadow: false,
            };
            if let Some(Value::Table(desc)) = args.0.get(1) {
                if let Ok(Some(kind)) = desc.get::<_, Option<String>>(ctx, "kind") {
                    entry.kind = match kind.as_str() {
                        "point" => Light3dKind::Point,
                        "spot" => Light3dKind::Spot,
                        "off" => Light3dKind::Off,
                        _ => Light3dKind::Directional,
                    };
                }
                if let Ok(v) = desc.get::<_, Value>(ctx, "position")
                    && let Some(p) = extract_vec3(ctx, &v)
                {
                    entry.position = p;
                }
                if let Ok(v) = desc.get::<_, Value>(ctx, "direction")
                    && let Some(d) = extract_vec3(ctx, &v)
                {
                    entry.direction = d;
                }
                if let Ok(v) = desc.get::<_, Value>(ctx, "color")
                    && let Some(rgb) = extract_color_linear_rgb(ctx, &v)
                {
                    entry.color = rgb;
                }
                if let Ok(v) = desc.get::<_, f64>(ctx, "intensity")
                    && let Some(f) = finite_f32(v)
                {
                    entry.intensity = f.max(0.0);
                }
                if let Ok(v) = desc.get::<_, f64>(ctx, "range")
                    && let Some(f) = finite_f32(v)
                {
                    entry.range = f.max(0.01);
                }
                if let Ok(v) = desc.get::<_, f64>(ctx, "innerAngle")
                    && let Some(f) = finite_f32(v)
                {
                    entry.inner_angle_deg = f.clamp(0.1, 89.0);
                }
                if let Ok(v) = desc.get::<_, f64>(ctx, "outerAngle")
                    && let Some(f) = finite_f32(v)
                {
                    entry.outer_angle_deg = f.clamp(entry.inner_angle_deg, 89.5);
                }
                if let Ok(Value::Boolean(b)) = desc.get::<_, Value>(ctx, "castShadow") {
                    entry.cast_shadow = b;
                }
                if let Ok(Value::Boolean(b)) = desc.get::<_, Value>(ctx, "enabled") {
                    entry.enabled = b;
                }
            }
            let h = w_light.borrow_mut().add_light(entry).map_err(host_err)?;
            let t = make_light_handle_table(ctx, h, &lmt).map_err(HostError::from)?;
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    let w_env = Rc::clone(world);
    let set_env_fn = vm
        .create_function("Scene3D.setEnvironment", move |ctx, args: MultiValue| {
            let preset = match val_string(ctx, args.0.get(1)).as_deref() {
                Some("warm") => Model3dEnvironmentPreset::Warm,
                Some("cool") => Model3dEnvironmentPreset::Cool,
                Some("dark") => Model3dEnvironmentPreset::Dark,
                Some("sunset") => Model3dEnvironmentPreset::Sunset,
                Some("neon") => Model3dEnvironmentPreset::Neon,
                _ => Model3dEnvironmentPreset::Studio,
            };
            let mut w = w_env.borrow_mut();
            w.environment = preset;
            w.dirty_render = true;
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_exp = Rc::clone(world);
    let set_exp_fn = vm
        .create_function("Scene3D.setExposure", move |_ctx, args: MultiValue| {
            if let Some(v) = val_f32(args.0.get(1)) {
                let mut w = w_exp.borrow_mut();
                w.exposure = v.clamp(0.05, 8.0);
                w.dirty_render = true;
            }
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_tm = Rc::clone(world);
    let set_tm_fn = vm
        .create_function("Scene3D.setToneMapping", move |ctx, args: MultiValue| {
            let mode = match val_string(ctx, args.0.get(1)).as_deref() {
                Some("aces") => Model3dToneMapping::Aces,
                Some("linear") => Model3dToneMapping::Linear,
                _ => Model3dToneMapping::AgX,
            };
            let mut w = w_tm.borrow_mut();
            w.tone_mapping = mode;
            w.dirty_render = true;
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_bg = Rc::clone(world);
    let set_bg_fn = vm
        .create_function("Scene3D.setBackground", move |ctx, args: MultiValue| {
            let bg = match args.0.get(1) {
                None | Some(Value::Nil) => None,
                Some(v) => extract_color_rgba(ctx, v),
            };
            let mut w = w_bg.borrow_mut();
            w.background = bg;
            w.dirty_render = true;
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_sh = Rc::clone(world);
    let set_sh_fn = vm
        .create_function("Scene3D.setShadows", move |ctx, args: MultiValue| {
            let mode = match val_string(ctx, args.0.get(1)).as_deref() {
                Some("contact") => Scene3dShadowMode::Contact,
                Some("directional") => Scene3dShadowMode::Directional,
                _ => Scene3dShadowMode::None,
            };
            let mut w = w_sh.borrow_mut();
            w.shadow_mode = mode;
            w.dirty_render = true;
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_emit = Rc::clone(world);
    let emit_fn = vm
        .create_function("Scene3D.emit", move |ctx, args: MultiValue| {
            let Some(name) = val_string(ctx, args.0.get(1)) else {
                return Err(host_err("scene:emit expected event name string"));
            };
            let payload = match args.0.get(2) {
                None | Some(Value::Nil) => ScriptEventPayload::None,
                Some(Value::Number(n)) => {
                    let Some(f) = finite_f32(*n) else {
                        return Err(host_err(
                            "scene:emit numeric payload must be finite and representable as f32",
                        ));
                    };
                    ScriptEventPayload::Number(f64::from(f))
                }
                Some(Value::Integer(i)) => {
                    let Some(f) = finite_f32(*i as f64) else {
                        return Err(host_err(
                            "scene:emit numeric payload must be finite and representable as f32",
                        ));
                    };
                    ScriptEventPayload::Number(f64::from(f))
                }
                Some(Value::Boolean(b)) => ScriptEventPayload::Bool(*b),
                Some(Value::String(s)) => {
                    ScriptEventPayload::String(s.to_str(ctx).map_err(HostError::from)?)
                }
                _ => {
                    return Err(host_err(
                        "scene:emit payload must be nil, number, boolean, or string",
                    ));
                }
            };
            w_emit
                .borrow_mut()
                .emit_event(name, payload)
                .map_err(host_err)?;
            Ok(())
        })
        .map_err(vm_init_err)?;

    let w_ray = Rc::clone(world);
    let emt_ray = mts.entity_mt.clone();
    let raycast_fn = vm
        .create_function("Scene3D.raycast", move |ctx, args: MultiValue| {
            let hit = (|| {
                let origin = args.0.get(1).and_then(|v| extract_vec3(ctx, v))?;
                let dir = args.0.get(2).and_then(|v| extract_vec3(ctx, v))?;
                let max_dist = parse_opt_non_neg_f32(args.0.get(3), 1_000.0)?;
                let mask = parse_opt_mask(args.0.get(4))?;
                w_ray
                    .borrow_mut()
                    .raycast_all(origin, dir, max_dist, mask)
                    .into_iter()
                    .next()
            })();
            let t = ctx.create_table().map_err(HostError::from)?;
            if let Some(h) = hit {
                let ent =
                    make_entity_handle_table(ctx, h.entity, &emt_ray).map_err(HostError::from)?;
                t.set(ctx, "hit", true).map_err(HostError::from)?;
                t.set(ctx, "entity", ent).map_err(HostError::from)?;
                t.set(ctx, "point", Value::Vector(h.point))
                    .map_err(HostError::from)?;
                t.set(ctx, "normal", Value::Vector(h.normal))
                    .map_err(HostError::from)?;
                t.set(ctx, "distance", f64::from(h.distance))
                    .map_err(HostError::from)?;
                t.set(ctx, "tag", h.tag.as_str()).map_err(HostError::from)?;
            } else {
                t.set(ctx, "hit", false).map_err(HostError::from)?;
                t.set(ctx, "entity", Value::Nil).map_err(HostError::from)?;
                t.set(ctx, "point", Value::Vector([0.0; 3]))
                    .map_err(HostError::from)?;
                t.set(ctx, "normal", Value::Vector([0.0, 1.0, 0.0]))
                    .map_err(HostError::from)?;
                t.set(ctx, "distance", 0.0f64).map_err(HostError::from)?;
                t.set(ctx, "tag", "").map_err(HostError::from)?;
            }
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    let w_rayall = Rc::clone(world);
    let emt_rayall = mts.entity_mt.clone();
    let raycast_all_fn = vm
        .create_function("Scene3D.raycastAll", move |ctx, args: MultiValue| {
            let out = ctx.create_table().map_err(HostError::from)?;
            let Some(origin) = args.0.get(1).and_then(|v| extract_vec3(ctx, v)) else {
                return Ok(Value::Table(out));
            };
            let Some(dir) = args.0.get(2).and_then(|v| extract_vec3(ctx, v)) else {
                return Ok(Value::Table(out));
            };
            let Some(max_dist) = parse_opt_non_neg_f32(args.0.get(3), 1_000.0) else {
                return Ok(Value::Table(out));
            };
            let Some(mask) = parse_opt_mask(args.0.get(4)) else {
                return Ok(Value::Table(out));
            };
            let hits = w_rayall
                .borrow_mut()
                .raycast_all(origin, dir, max_dist, mask);
            for (i, h) in hits.into_iter().enumerate() {
                let row = ctx.create_table().map_err(HostError::from)?;
                let ent = make_entity_handle_table(ctx, h.entity, &emt_rayall)
                    .map_err(HostError::from)?;
                row.set(ctx, "hit", true).map_err(HostError::from)?;
                row.set(ctx, "entity", ent).map_err(HostError::from)?;
                row.set(ctx, "point", Value::Vector(h.point))
                    .map_err(HostError::from)?;
                row.set(ctx, "normal", Value::Vector(h.normal))
                    .map_err(HostError::from)?;
                row.set(ctx, "distance", f64::from(h.distance))
                    .map_err(HostError::from)?;
                row.set(ctx, "tag", h.tag.as_str())
                    .map_err(HostError::from)?;
                out.set(ctx, (i + 1) as i64, row).map_err(HostError::from)?;
            }
            Ok(Value::Table(out))
        })
        .map_err(vm_init_err)?;

    let w_osp = Rc::clone(world);
    let emt_osp = mts.entity_mt.clone();
    let overlap_sphere_fn = vm
        .create_function("Scene3D.overlapSphere", move |ctx, args: MultiValue| {
            let out = ctx.create_table().map_err(HostError::from)?;
            let Some(center) = args.0.get(1).and_then(|v| extract_vec3(ctx, v)) else {
                return Ok(Value::Table(out));
            };
            let Some(radius) = val_f32(args.0.get(2)).filter(|&r| r >= 0.0) else {
                return Ok(Value::Table(out));
            };
            let Some(mask) = parse_opt_mask(args.0.get(3)) else {
                return Ok(Value::Table(out));
            };
            let ents = w_osp.borrow_mut().overlap_sphere(center, radius, mask);
            for (i, eh) in ents.into_iter().enumerate() {
                let t = make_entity_handle_table(ctx, eh, &emt_osp).map_err(HostError::from)?;
                out.set(ctx, (i + 1) as i64, t).map_err(HostError::from)?;
            }
            Ok(Value::Table(out))
        })
        .map_err(vm_init_err)?;

    let w_oaabb = Rc::clone(world);
    let emt_oaabb = mts.entity_mt.clone();
    let overlap_aabb_fn = vm
        .create_function("Scene3D.overlapAabb", move |ctx, args: MultiValue| {
            let out = ctx.create_table().map_err(HostError::from)?;
            let Some(min_v) = args.0.get(1).and_then(|v| extract_vec3(ctx, v)) else {
                return Ok(Value::Table(out));
            };
            let Some(max_v) = args.0.get(2).and_then(|v| extract_vec3(ctx, v)) else {
                return Ok(Value::Table(out));
            };
            let Some(mask) = parse_opt_mask(args.0.get(3)) else {
                return Ok(Value::Table(out));
            };
            let ents = w_oaabb.borrow_mut().overlap_aabb(min_v, max_v, mask);
            for (i, eh) in ents.into_iter().enumerate() {
                let t = make_entity_handle_table(ctx, eh, &emt_oaabb).map_err(HostError::from)?;
                out.set(ctx, (i + 1) as i64, t).map_err(HostError::from)?;
            }
            Ok(Value::Table(out))
        })
        .map_err(vm_init_err)?;

    let w_haptic = Rc::clone(world);
    let haptic_fn = vm
        .create_host_function("Scene3D.haptic", move |ctx| {
            let first_arg: isize = if is_scene3d_receiver(ctx, 1) { 2 } else { 1 };
            // Parse Luau arguments before borrowing `w_haptic` so any `__index`
            // metamethod re-entering `scene:*` cannot trip a RefCell borrow panic.
            if let Some(req) = crate::haptic::parse_luau_haptic_args(ctx, first_arg)? {
                w_haptic.borrow_mut().queue_haptic(req);
            }
            Ok(0)
        })
        .map_err(vm_init_err)?;

    let w_stop_haptics = Rc::clone(world);
    let stop_haptics_fn = vm
        .create_host_function("Scene3D.stopHaptics", move |_ctx| {
            w_stop_haptics
                .borrow_mut()
                .queue_haptic(crate::haptic::ScriptHapticRequest::Stop);
            Ok(0)
        })
        .map_err(vm_init_err)?;

    methods.set(vm, "model", model_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "material", material_fn)
        .map_err(vm_init_err)?;
    methods.set(vm, "image", image_fn).map_err(vm_init_err)?;
    methods.set(vm, "audio", audio_fn).map_err(vm_init_err)?;
    methods.set(vm, "spawn", spawn_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "spawnBatch", spawn_batch_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "addLight", add_light_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setEnvironment", set_env_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setExposure", set_exp_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setToneMapping", set_tm_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setBackground", set_bg_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "setShadows", set_sh_fn)
        .map_err(vm_init_err)?;
    methods.set(vm, "emit", emit_fn).map_err(vm_init_err)?;
    methods.set(vm, "haptic", haptic_fn).map_err(vm_init_err)?;
    methods
        .set(vm, "stopHaptics", stop_haptics_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "raycast", raycast_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "raycastAll", raycast_all_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "overlapSphere", overlap_sphere_fn)
        .map_err(vm_init_err)?;
    methods
        .set(vm, "overlapAabb", overlap_aabb_fn)
        .map_err(vm_init_err)?;

    // Dynamic property lookup (`width`, `height`, `pixelRatio`, `reducedMotion`, `time`, `dt`, `camera`)
    let w_idx = Rc::clone(world);
    let cam_idx = camera_table.clone();
    let methods_idx = methods.clone();
    let index_fn = vm
        .create_host_function("Scene3D.__index", move |ctx| {
            enum SceneField {
                Width,
                Height,
                PixelRatio,
                ReducedMotion,
                Time,
                Dt,
                Camera,
                Other,
            }
            let Some(field) = ctx.with_string_arg(2, |bytes| match bytes {
                b"width" => SceneField::Width,
                b"height" => SceneField::Height,
                b"pixelRatio" => SceneField::PixelRatio,
                b"reducedMotion" => SceneField::ReducedMotion,
                b"time" => SceneField::Time,
                b"dt" => SceneField::Dt,
                b"camera" => SceneField::Camera,
                _ => SceneField::Other,
            }) else {
                ctx.push(Value::Nil)?;
                return Ok(1);
            };
            match field {
                SceneField::Width => ctx.push(f64::from(w_idx.borrow().width))?,
                SceneField::Height => ctx.push(f64::from(w_idx.borrow().height))?,
                SceneField::PixelRatio => ctx.push(f64::from(w_idx.borrow().pixel_ratio))?,
                SceneField::ReducedMotion => ctx.push(w_idx.borrow().reduced_motion)?,
                SceneField::Time => ctx.push(f64::from(w_idx.borrow().elapsed_time))?,
                SceneField::Dt => ctx.push(f64::from(w_idx.borrow().last_dt))?,
                SceneField::Camera => ctx.push(cam_idx.clone())?,
                SceneField::Other => {
                    let key = ctx.value(2)?;
                    let val: Value = methods_idx.raw_get(ctx, key).map_err(HostError::from)?;
                    ctx.push(val)?;
                }
            }
            Ok(1)
        })
        .map_err(vm_init_err)?;

    let mt = vm.create_table().map_err(vm_init_err)?;
    let receiver_marker = vm
        .create_userdata(Scene3dReceiverMarker)
        .map_err(vm_init_err)?;
    mt.set(vm, "__nux_scene3d", receiver_marker)
        .map_err(vm_init_err)?;
    mt.set(vm, "__index", index_fn).map_err(vm_init_err)?;
    scene.set_metatable(vm, Some(&mt)).map_err(vm_init_err)?;
    Ok(scene)
}

// =========================================================================
// Global Constructors (`late`, `Vector`, `Color`, `Quat`, `Mat4`, `Mesh3D`)
// =========================================================================

fn install_globals(
    vm: &mut Vm,
    world: &Rc<RefCell<Scene3dWorld>>,
    mts: &Scene3dMetatables,
) -> Result<(), ScriptError> {
    let globals = vm.globals().map_err(vm_init_err)?;

    let late_fn = vm
        .create_function("late", |_ctx, ()| Ok(Value::Nil))
        .map_err(vm_init_err)?;
    globals.set(vm, "late", late_fn).map_err(vm_init_err)?;

    // Vector.xy compatibility helper
    let vector_tbl = vm.create_table().map_err(vm_init_err)?;
    let vec_xy = vm
        .create_function("Vector.xy", |ctx, (x, y): (f64, f64)| {
            let t = ctx.create_table().map_err(HostError::from)?;
            t.set(ctx, "x", x).map_err(HostError::from)?;
            t.set(ctx, "y", y).map_err(HostError::from)?;
            Ok(t)
        })
        .map_err(vm_init_err)?;
    vector_tbl.set(vm, "xy", vec_xy).map_err(vm_init_err)?;
    globals.set(vm, "Vector", vector_tbl).map_err(vm_init_err)?;

    // Color.rgb / Color.rgba / Color.hex
    let color_tbl = vm.create_table().map_err(vm_init_err)?;
    let color_rgb = vm
        .create_host_function("Color.rgb", |ctx| {
            let r = match ctx.arg_f64(1) {
                Some(v) => v,
                None => ctx.get::<f64>(1)?,
            };
            let g = match ctx.arg_f64(2) {
                Some(v) => v,
                None => ctx.get::<f64>(2)?,
            };
            let b = match ctx.arg_f64(3) {
                Some(v) => v,
                None => ctx.get::<f64>(3)?,
            };
            let c: ColorInt = 0xff00_0000u32
                | (((r.clamp(0.0, 255.0) as u32) & 0xff) << 16)
                | (((g.clamp(0.0, 255.0) as u32) & 0xff) << 8)
                | ((b.clamp(0.0, 255.0) as u32) & 0xff);
            ctx.push(f64::from(c))?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let color_rgba = vm
        .create_host_function("Color.rgba", |ctx| {
            let r = match ctx.arg_f64(1) {
                Some(v) => v,
                None => ctx.get::<f64>(1)?,
            };
            let g = match ctx.arg_f64(2) {
                Some(v) => v,
                None => ctx.get::<f64>(2)?,
            };
            let b = match ctx.arg_f64(3) {
                Some(v) => v,
                None => ctx.get::<f64>(3)?,
            };
            let a = match ctx.arg_f64(4) {
                Some(v) => v,
                None => ctx.get::<f64>(4)?,
            };
            let c: ColorInt = (((a.clamp(0.0, 255.0) as u32) & 0xff) << 24)
                | (((r.clamp(0.0, 255.0) as u32) & 0xff) << 16)
                | (((g.clamp(0.0, 255.0) as u32) & 0xff) << 8)
                | ((b.clamp(0.0, 255.0) as u32) & 0xff);
            ctx.push(f64::from(c))?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let color_hex = vm
        .create_host_function("Color.hex", |ctx| {
            let parse_hex = |s: &str| -> ColorInt {
                let hex = s.trim().trim_start_matches('#');
                match hex.len() {
                    6 => u32::from_str_radix(hex, 16)
                        .map(|rgb| 0xff00_0000 | rgb)
                        .unwrap_or(0xffff_ffff),
                    8 => u32::from_str_radix(hex, 16)
                        .map(|rgba| {
                            let r = (rgba >> 24) & 0xff;
                            let g = (rgba >> 16) & 0xff;
                            let b = (rgba >> 8) & 0xff;
                            let a = rgba & 0xff;
                            (a << 24) | (r << 16) | (g << 8) | b
                        })
                        .unwrap_or(0xffff_ffff),
                    _ => 0xffff_ffff,
                }
            };
            let c = ctx
                .with_string_arg(1, |bytes| {
                    std::str::from_utf8(bytes)
                        .ok()
                        .map(parse_hex)
                        .unwrap_or(0xffff_ffff)
                })
                .unwrap_or(0xffff_ffff);
            ctx.push(f64::from(c))?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    color_tbl.set(vm, "rgb", color_rgb).map_err(vm_init_err)?;
    color_tbl.set(vm, "rgba", color_rgba).map_err(vm_init_err)?;
    color_tbl.set(vm, "hex", color_hex).map_err(vm_init_err)?;
    globals.set(vm, "Color", color_tbl).map_err(vm_init_err)?;

    // Quat global constructors
    let quat_tbl = vm.create_table().map_err(vm_init_err)?;
    let qmt_id = mts.quat_mt.clone();
    let k_qid = Rc::clone(&mts.keys);
    let q_id = vm
        .create_host_function("Quat.identity", move |ctx| {
            push_quat(ctx, quat::IDENTITY, &k_qid, &qmt_id)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let qmt_eul = mts.quat_mt.clone();
    let k_qeul = Rc::clone(&mts.keys);
    let q_eul = vm
        .create_host_function("Quat.fromEuler", move |ctx| {
            let [rx, ry, rz] = if ctx.top() >= 3 {
                [
                    arg_f32(ctx, 1).unwrap_or(0.0),
                    arg_f32(ctx, 2).unwrap_or(0.0),
                    arg_f32(ctx, 3).unwrap_or(0.0),
                ]
            } else {
                extract_vec3_arg(ctx, 1, &k_qeul).unwrap_or([0.0; 3])
            };
            push_quat(ctx, quat::from_euler_yxz(rx, ry, rz), &k_qeul, &qmt_eul)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let qmt_aa = mts.quat_mt.clone();
    let k_qaa = Rc::clone(&mts.keys);
    let q_aa = vm
        .create_host_function("Quat.fromAxisAngle", move |ctx| {
            let axis = extract_vec3_arg(ctx, 1, &k_qaa).unwrap_or([0.0, 1.0, 0.0]);
            let angle = arg_f32(ctx, 2).unwrap_or(0.0);
            push_quat(ctx, quat::from_axis_angle(axis, angle), &k_qaa, &qmt_aa)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let qmt_look = mts.quat_mt.clone();
    let k_qlook = Rc::clone(&mts.keys);
    let q_look = vm
        .create_host_function("Quat.lookRotation", move |ctx| {
            let fwd = extract_vec3_arg(ctx, 1, &k_qlook).unwrap_or([0.0, 0.0, -1.0]);
            let up = extract_vec3_arg(ctx, 2, &k_qlook).unwrap_or([0.0, 1.0, 0.0]);
            push_quat(ctx, quat::look_rotation(fwd, up), &k_qlook, &qmt_look)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let qmt_slerp = mts.quat_mt.clone();
    let k_qslerp = Rc::clone(&mts.keys);
    let q_slerp = vm
        .create_host_function("Quat.slerp", move |ctx| {
            let a = extract_quat_arg(ctx, 1, &k_qslerp).unwrap_or(quat::IDENTITY);
            let b = extract_quat_arg(ctx, 2, &k_qslerp).unwrap_or(quat::IDENTITY);
            let t_val = arg_f32(ctx, 3).unwrap_or(0.0);
            push_quat(ctx, quat::slerp(a, b, t_val), &k_qslerp, &qmt_slerp)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    quat_tbl.set(vm, "identity", q_id).map_err(vm_init_err)?;
    quat_tbl.set(vm, "fromEuler", q_eul).map_err(vm_init_err)?;
    quat_tbl
        .set(vm, "fromAxisAngle", q_aa)
        .map_err(vm_init_err)?;
    quat_tbl
        .set(vm, "lookRotation", q_look)
        .map_err(vm_init_err)?;
    quat_tbl.set(vm, "slerp", q_slerp).map_err(vm_init_err)?;
    globals.set(vm, "Quat", quat_tbl).map_err(vm_init_err)?;

    // Mat4 global constructors
    let mat4_tbl = vm.create_table().map_err(vm_init_err)?;
    let mmt_id = mts.mat4_mt.clone();
    let m_id = vm
        .create_host_function("Mat4.identity", move |ctx| {
            push_mat4(ctx, model_math::IDENTITY, &mmt_id)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let mmt_trs = mts.mat4_mt.clone();
    let k_mtrs = Rc::clone(&mts.keys);
    let m_trs = vm
        .create_host_function("Mat4.trs", move |ctx| {
            let pos = extract_vec3_arg(ctx, 1, &k_mtrs).unwrap_or([0.0; 3]);
            let rot = extract_quat_arg(ctx, 2, &k_mtrs).unwrap_or(quat::IDENTITY);
            let scale = extract_scale_arg(ctx, 3, &k_mtrs).unwrap_or([1.0; 3]);
            push_mat4(ctx, model_math::trs(pos, rot, scale), &mmt_trs)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let mmt_trans = mts.mat4_mt.clone();
    let k_mtrans = Rc::clone(&mts.keys);
    let m_trans = vm
        .create_host_function("Mat4.fromTranslation", move |ctx| {
            let p = extract_vec3_arg(ctx, 1, &k_mtrans).unwrap_or([0.0; 3]);
            push_mat4(
                ctx,
                model_math::trs(p, quat::IDENTITY, [1.0; 3]),
                &mmt_trans,
            )?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let mmt_scale = mts.mat4_mt.clone();
    let k_mscale = Rc::clone(&mts.keys);
    let m_scale = vm
        .create_host_function("Mat4.fromScale", move |ctx| {
            let s = extract_scale_arg(ctx, 1, &k_mscale).unwrap_or([1.0; 3]);
            push_mat4(
                ctx,
                model_math::trs([0.0; 3], quat::IDENTITY, s),
                &mmt_scale,
            )?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let mmt_rx = mts.mat4_mt.clone();
    let m_rx = vm
        .create_host_function("Mat4.fromRotationX", move |ctx| {
            let a = arg_f32(ctx, 1).unwrap_or(0.0);
            let q = quat::from_axis_angle([1.0, 0.0, 0.0], a);
            push_mat4(ctx, quat::to_matrix(q), &mmt_rx)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let mmt_ry = mts.mat4_mt.clone();
    let m_ry = vm
        .create_host_function("Mat4.fromRotationY", move |ctx| {
            let a = arg_f32(ctx, 1).unwrap_or(0.0);
            let q = quat::from_axis_angle([0.0, 1.0, 0.0], a);
            push_mat4(ctx, quat::to_matrix(q), &mmt_ry)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let mmt_rz = mts.mat4_mt.clone();
    let m_rz = vm
        .create_host_function("Mat4.fromRotationZ", move |ctx| {
            let a = arg_f32(ctx, 1).unwrap_or(0.0);
            let q = quat::from_axis_angle([0.0, 0.0, 1.0], a);
            push_mat4(ctx, quat::to_matrix(q), &mmt_rz)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let mmt_la = mts.mat4_mt.clone();
    let k_mla = Rc::clone(&mts.keys);
    let m_la = vm
        .create_host_function("Mat4.lookAt", move |ctx| {
            let eye = extract_vec3_arg(ctx, 1, &k_mla).unwrap_or([0.0, 0.0, 4.0]);
            let target = extract_vec3_arg(ctx, 2, &k_mla).unwrap_or([0.0; 3]);
            let up = extract_vec3_arg(ctx, 3, &k_mla).unwrap_or([0.0, 1.0, 0.0]);
            push_mat4(ctx, spatial::look_at_matrix(eye, target, up), &mmt_la)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let mmt_persp = mts.mat4_mt.clone();
    let m_persp = vm
        .create_host_function("Mat4.perspective", move |ctx| {
            let fov = arg_f32(ctx, 1).unwrap_or(40.0).clamp(1.0, 175.0);
            let aspect = arg_f32(ctx, 2).unwrap_or(1.0).max(1e-4);
            let near = arg_f32(ctx, 3).unwrap_or(0.05).max(1e-4);
            let far = arg_f32(ctx, 4).unwrap_or(200.0).max(near + 0.01);
            push_mat4(
                ctx,
                spatial::perspective_matrix(fov.to_radians(), aspect, near, far),
                &mmt_persp,
            )?;
            Ok(1)
        })
        .map_err(vm_init_err)?;
    let mmt_ortho = mts.mat4_mt.clone();
    let m_ortho = vm
        .create_host_function("Mat4.ortho", move |ctx| {
            let hw = arg_f32(ctx, 1).unwrap_or(5.0).max(1e-3);
            let hh = arg_f32(ctx, 2).unwrap_or(5.0).max(1e-3);
            let near = arg_f32(ctx, 3).unwrap_or(0.05).max(1e-4);
            let far = arg_f32(ctx, 4).unwrap_or(200.0).max(near + 0.01);
            push_mat4(ctx, spatial::ortho_matrix(hw, hh, near, far), &mmt_ortho)?;
            Ok(1)
        })
        .map_err(vm_init_err)?;

    mat4_tbl.set(vm, "identity", m_id).map_err(vm_init_err)?;
    mat4_tbl.set(vm, "trs", m_trs).map_err(vm_init_err)?;
    mat4_tbl
        .set(vm, "fromTranslation", m_trans)
        .map_err(vm_init_err)?;
    mat4_tbl
        .set(vm, "fromScale", m_scale)
        .map_err(vm_init_err)?;
    mat4_tbl
        .set(vm, "fromRotationX", m_rx)
        .map_err(vm_init_err)?;
    mat4_tbl
        .set(vm, "fromRotationY", m_ry)
        .map_err(vm_init_err)?;
    mat4_tbl
        .set(vm, "fromRotationZ", m_rz)
        .map_err(vm_init_err)?;
    mat4_tbl.set(vm, "lookAt", m_la).map_err(vm_init_err)?;
    mat4_tbl
        .set(vm, "perspective", m_persp)
        .map_err(vm_init_err)?;
    mat4_tbl.set(vm, "ortho", m_ortho).map_err(vm_init_err)?;
    globals.set(vm, "Mat4", mat4_tbl).map_err(vm_init_err)?;

    // Mesh3D global builders
    let mesh_tbl = vm.create_table().map_err(vm_init_err)?;

    let w_box = Rc::clone(world);
    let mmt_box = mts.mesh_mt.clone();
    let box_fn = vm
        .create_function("Mesh3D.box", move |ctx, args: MultiValue| {
            let w = val_f32(args.0.first()).unwrap_or(1.0);
            let h = val_f32(args.0.get(1)).unwrap_or(w);
            let d = val_f32(args.0.get(2)).unwrap_or(w);
            let (mesh, bounds) = primitive::build_box(w, h, d);
            let handle = w_box
                .borrow_mut()
                .alloc_procedural_mesh(mesh, bounds, false)
                .map_err(host_err)?;
            let t = make_mesh_handle_table(ctx, handle, &mmt_box).map_err(HostError::from)?;
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    let w_sph = Rc::clone(world);
    let mmt_sph = mts.mesh_mt.clone();
    let sph_fn = vm
        .create_function("Mesh3D.sphere", move |ctx, args: MultiValue| {
            let radius = val_f32(args.0.first()).unwrap_or(0.5);
            let segs = val_f64(args.0.get(1)).unwrap_or(24.0).clamp(3.0, 128.0) as u32;
            let rings = val_f64(args.0.get(2)).unwrap_or(16.0).clamp(2.0, 64.0) as u32;
            let (mesh, bounds) = primitive::build_sphere(radius, segs, rings);
            let handle = w_sph
                .borrow_mut()
                .alloc_procedural_mesh(mesh, bounds, false)
                .map_err(host_err)?;
            let t = make_mesh_handle_table(ctx, handle, &mmt_sph).map_err(HostError::from)?;
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    let w_pln = Rc::clone(world);
    let mmt_pln = mts.mesh_mt.clone();
    let pln_fn = vm
        .create_function("Mesh3D.plane", move |ctx, args: MultiValue| {
            let w = val_f32(args.0.first()).unwrap_or(1.0);
            let d = val_f32(args.0.get(1)).unwrap_or(w);
            let sx = val_f64(args.0.get(2)).unwrap_or(1.0).clamp(1.0, 255.0) as u32;
            let sz = val_f64(args.0.get(3)).unwrap_or(1.0).clamp(1.0, 255.0) as u32;
            let (mesh, bounds) = primitive::build_plane(w, d, sx, sz);
            let handle = w_pln
                .borrow_mut()
                .alloc_procedural_mesh(mesh, bounds, false)
                .map_err(host_err)?;
            let t = make_mesh_handle_table(ctx, handle, &mmt_pln).map_err(HostError::from)?;
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    let w_cyl = Rc::clone(world);
    let mmt_cyl = mts.mesh_mt.clone();
    let cyl_fn = vm
        .create_function("Mesh3D.cylinder", move |ctx, args: MultiValue| {
            let rt = val_f32(args.0.first()).unwrap_or(0.5);
            let rb = val_f32(args.0.get(1)).unwrap_or(rt);
            let h = val_f32(args.0.get(2)).unwrap_or(1.0);
            let segs = val_f64(args.0.get(3)).unwrap_or(24.0).clamp(3.0, 128.0) as u32;
            let (mesh, bounds) = primitive::build_cylinder(rt, rb, h, segs);
            let handle = w_cyl
                .borrow_mut()
                .alloc_procedural_mesh(mesh, bounds, false)
                .map_err(host_err)?;
            let t = make_mesh_handle_table(ctx, handle, &mmt_cyl).map_err(HostError::from)?;
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    let w_cap = Rc::clone(world);
    let mmt_cap = mts.mesh_mt.clone();
    let cap_fn = vm
        .create_function("Mesh3D.capsule", move |ctx, args: MultiValue| {
            let r = val_f32(args.0.first()).unwrap_or(0.25);
            let h = val_f32(args.0.get(1)).unwrap_or(1.0);
            let segs = val_f64(args.0.get(2)).unwrap_or(24.0).clamp(3.0, 128.0) as u32;
            let (mesh, bounds) = primitive::build_capsule(r, h, segs);
            let handle = w_cap
                .borrow_mut()
                .alloc_procedural_mesh(mesh, bounds, false)
                .map_err(host_err)?;
            let t = make_mesh_handle_table(ctx, handle, &mmt_cap).map_err(HostError::from)?;
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    let w_data = Rc::clone(world);
    let mmt_data = mts.mesh_mt.clone();
    let from_data_fn = vm
        .create_function("Mesh3D.fromData", move |ctx, args: MultiValue| {
            let Some(Value::Table(desc)) = args.0.first() else {
                return Err(host_err("Mesh3D.fromData expected descriptor table"));
            };
            let pos_val: Value = desc.get(ctx, "positions").map_err(HostError::from)?;
            let positions = extract_vec3_list(ctx, &pos_val, MAX_PROCEDURAL_VERTICES)?;
            let idx_fmt = match desc.get::<_, Value>(ctx, "indexFormat") {
                Ok(v) if !v.is_nil() => {
                    let fmt = val_string(ctx, Some(&v)).ok_or_else(|| {
                        host_err("Mesh3D.fromData indexFormat must be 'u16' or 'u32'")
                    })?;
                    match fmt.to_ascii_lowercase().as_str() {
                        "u16" | "uint16" => IndexBufferFormat::U16,
                        "u32" | "uint32" => IndexBufferFormat::U32,
                        _ => {
                            return Err(host_err(
                                "Mesh3D.fromData indexFormat must be 'u16' or 'u32'",
                            ));
                        }
                    }
                }
                _ => IndexBufferFormat::Auto,
            };
            let idx_val: Value = desc.get(ctx, "indices").map_err(HostError::from)?;
            let indices = extract_index_list(
                ctx,
                &idx_val,
                idx_fmt,
                positions.len(),
                MAX_PROCEDURAL_INDICES,
            )?;
            let normals = match desc.get::<_, Value>(ctx, "normals") {
                Ok(v) if !v.is_nil() => Some(extract_vec3_list(ctx, &v, MAX_PROCEDURAL_VERTICES)?),
                _ => None,
            };
            let uvs = match desc.get::<_, Value>(ctx, "uvs") {
                Ok(v) if !v.is_nil() => Some(extract_vec2_list(ctx, &v, MAX_PROCEDURAL_VERTICES)?),
                _ => None,
            };
            let colors = match desc.get::<_, Value>(ctx, "colors") {
                Ok(v) if !v.is_nil() => Some(extract_color_list(ctx, &v, MAX_PROCEDURAL_VERTICES)?),
                _ => None,
            };
            let dynamic = matches!(
                desc.get::<_, Value>(ctx, "dynamic"),
                Ok(Value::Boolean(true))
            );
            let (mesh, bounds) = primitive::build_from_data(
                &positions,
                normals.as_deref(),
                uvs.as_deref(),
                colors.as_deref(),
                &indices,
            )
            .map_err(host_err)?;
            let handle = w_data
                .borrow_mut()
                .alloc_procedural_mesh(mesh, bounds, dynamic)
                .map_err(host_err)?;
            let t = make_mesh_handle_table(ctx, handle, &mmt_data).map_err(HostError::from)?;
            Ok(Value::Table(t))
        })
        .map_err(vm_init_err)?;

    mesh_tbl.set(vm, "box", box_fn).map_err(vm_init_err)?;
    mesh_tbl.set(vm, "sphere", sph_fn).map_err(vm_init_err)?;
    mesh_tbl.set(vm, "plane", pln_fn).map_err(vm_init_err)?;
    mesh_tbl.set(vm, "cylinder", cyl_fn).map_err(vm_init_err)?;
    mesh_tbl.set(vm, "capsule", cap_fn).map_err(vm_init_err)?;
    mesh_tbl
        .set(vm, "fromData", from_data_fn)
        .map_err(vm_init_err)?;
    globals.set(vm, "Mesh3D", mesh_tbl).map_err(vm_init_err)?;

    Ok(())
}

#[cfg(test)]
mod host_binding_tests {
    use super::*;
    use nux_luau_compiler::functions::compile::{SafeCompileOptions, compile_source};

    fn compile(source: &str) -> Vec<u8> {
        compile_source(source, &SafeCompileOptions::default()).expect("compile test luau")
    }

    #[test]
    fn host_bindings_preserve_proxy_tables_validation_and_zero_copy_buffers() {
        let registry = Rc::new(RefCell::new(super::super::Scene3dAssetRegistry::default()));
        {
            let mut reg = registry.borrow_mut();
            let shader = super::super::RegisteredShaderAsset {
                asset_id: 7,
                name: "test_shader".to_owned(),
                artifact_bytes: std::sync::Arc::from([] as [u8; 0]),
                provenance: None,
                interface: nux_render_api::ShaderInterface {
                    hook_kind: nux_render_api::ShaderHookKind::Material3d,
                    geometry: nux_render_api::ShaderGeometryKind::Quad,
                    reads: nux_render_api::ShaderReadFlags::default(),
                    ubo_size: 32,
                    fields: vec![
                        nux_render_api::UniformField {
                            name: "u_f32".to_owned(),
                            kind: nux_render_api::UniformFieldKind::F32,
                            byte_offset: 0,
                            byte_size: 4,
                            default: None,
                            range: None,
                        },
                        nux_render_api::UniformField {
                            name: "u_vec2".to_owned(),
                            kind: nux_render_api::UniformFieldKind::Vec2,
                            byte_offset: 8,
                            byte_size: 8,
                            default: None,
                            range: None,
                        },
                        nux_render_api::UniformField {
                            name: "u_vec4".to_owned(),
                            kind: nux_render_api::UniformFieldKind::Vec4,
                            byte_offset: 16,
                            byte_size: 16,
                            default: None,
                            range: None,
                        },
                    ],
                    textures: Vec::new(),
                    passes: Vec::new(),
                    material_flags: nux_render_api::Material3dFlags::default(),
                },
            };
            reg.shaders_by_id.insert(7, shader);
            reg.shader_names.insert("test_shader".to_owned(), 7);
        }

        let world = Rc::new(RefCell::new(Scene3dWorld::new(
            NodeIdx::NONE,
            Rc::clone(&registry),
            Rc::new(Cell::new(1)),
        )));
        let bc = compile(
            r##"
            return function(scene)
                local e = scene:spawn(Mesh3D.box(1, 1, 1))
                -- Proxy table with raw x/y and metatable-provided z must invoke __index.
                local proxy_vec = setmetatable({ x = 1, y = 2 }, { __index = { z = 5 } })
                e:setPosition(proxy_vec)
                local p = e:position()
                assert(p.x == 1 and p.y == 2 and p.z == 5, "proxy vec3 z via __index failed")

                -- Invalid non-numeric z must be rejected, not defaulted to 0.
                e:setPosition({ x = 9, y = 9, z = "bad" })
                local p2 = e:position()
                assert(p2.x == 1 and p2.y == 2 and p2.z == 5, "invalid z must not overwrite pos")

                -- Proxy table with raw _kind and metatable-provided _slot/_gen.
                local proxy_e = setmetatable(
                    { _kind = "entity" },
                    { __index = { _slot = e._slot, _gen = e._gen } }
                )
                assert(e:alive() and getmetatable(e).__index.alive(proxy_e), "proxy handle failed")

                -- Proxy color with metatable alpha + Material3D:set validation.
                local mat = scene:material("test_shader")
                local proxy_col = setmetatable({ r = 0.25, g = 0.5, b = 0.75 }, { __index = { a = 0.2 } })
                mat:set("u_f32", 2.5)
                mat:set("u_vec2", proxy_vec)
                mat:set("u_vec4", proxy_col)
                local ok_missing = pcall(function() mat:set("u_f32") end)
                assert(not ok_missing, "missing uniform value must error")
                local ok_unknown = pcall(function() mat:set("u_nope", 1.0) end)
                assert(not ok_unknown, "unknown uniform must error")

                -- Color.rgb / Color.rgba / Color.hex (non-strings default to white, no number coercion).
                assert(Color.rgb(255, 0, 128) == 0xffff0080)
                assert(Color.rgba(1, 2, 3, 4) == 0x04010203)
                assert(Color.hex("#112233") == 0xff112233)
                assert(Color.hex(nil) == 0xffffffff, "Color.hex(nil) must return white")
                assert(Color.hex(123456) == 0xffffffff, "Color.hex(number) must not coerce to hex")

                -- Numeric-string coercion in plain Quat, Mat4, handle, and Color tables.
                e:setRotation({ x = "1", y = 0, z = 0, w = 0 })
                local q = e:rotation()
                assert(math.abs(q.x - 1.0) < 1e-5 and math.abs(q.w) < 1e-5, "plain quat string coercion failed")

                local str_handle = { _kind = "entity", _slot = tostring(e._slot), _gen = tostring(e._gen) }
                assert(getmetatable(e).__index.alive(str_handle), "plain handle string coercion failed")

                local str_mat = {
                    "1", 0, 0, 0,
                    0, 1, 0, 0,
                    0, 0, 1, 0,
                    3, 4, 5, 1,
                }
                local tp = getmetatable(Mat4.identity()).__index.transformPoint(str_mat, vector.create(0, 0, 0))
                assert(tp.x == 3 and tp.y == 4 and tp.z == 5, "plain mat4 string coercion failed")

                -- Color channel alias finiteness validation & string coercion.
                mat:set("u_vec4", { r = math.huge, x = 0.2, g = 0.4, b = 0.6, a = math.huge, w = 0.25 })
                e:setTint({ r = "0.5", g = 0.25, b = 0.75, a = "0.5" })

                -- InstanceBatch3D:writeBuffer zero-copy path: valid + non-finite rejection.
                local batch = scene:spawnBatch(Mesh3D.box(1, 1, 1), 2)
                local buf = buffer.create(96)
                buffer.writef32(buf, 0, 1.0)
                batch:writeBuffer(buf, 1)
                assert(batch:count() == 1)
                buffer.writef32(buf, 0, 0 / 0)
                local ok_nan = pcall(function() batch:writeBuffer(buf, 1) end)
                assert(not ok_nan, "writeBuffer must reject NaN float")

                -- Mesh3D:updatePositions zero-copy buffer path: valid + non-finite rejection.
                local tri = Mesh3D.fromData({
                    positions = { vector.create(0, 0, 0), vector.create(1, 0, 0), vector.create(0, 1, 0) },
                    indices = { 0, 1, 2 },
                    dynamic = true,
                })
                local pbuf = buffer.create(36)
                buffer.writef32(pbuf, 12, 2.0)
                buffer.writef32(pbuf, 28, 3.0)
                tri:updatePositions(pbuf, true)
                local b = tri:bounds()
                assert(b.max.x == 2.0 and b.max.y == 3.0)
                buffer.writef32(pbuf, 0, 1 / 0)
                local ok_inf = pcall(function() tri:updatePositions(pbuf, true) end)
                assert(not ok_inf, "updatePositions must reject Inf float")

                return {
                    update = function() end,
                }
            end
            "##,
        );

        let inputs = HashMap::new();
        let slot_videos = HashMap::new();
        let mut state = Scene3dVmState::instantiate(
            "host_binding_tests.luau",
            &bc,
            &inputs,
            &slot_videos,
            Rc::clone(&world),
            Rc::new(Cell::new(1_000_000)),
            None,
        )
        .expect("scene3d host binding test script must succeed");
        state.call_update(&world).expect("update must succeed");
        let w = world.borrow();
        assert_eq!(
            w.materials[0].uniform_values.get("u_vec4"),
            Some(&ShaderUniformValue::Vec4([0.2, 0.4, 0.6, 0.25])),
            "non-finite color channel aliases must fall through to finite aliases"
        );
        assert_eq!(
            w.tint[0],
            [0.5, 0.25, 0.75, 0.5],
            "plain color table numeric-string channels must coerce cleanly"
        );
    }
}
