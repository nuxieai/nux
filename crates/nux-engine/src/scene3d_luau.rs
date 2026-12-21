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

use nux_luau_vm::{
    Function, HostCtx, HostError, LuaString, MultiValue, NativeHostFn, Table, Value, Vm,
};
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
    #[inline(never)]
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

/// Per-VM shared host state stored in `Vm::app_data` so every Scene3D method
/// and global constructor is a stateless `NativeHostFn` function pointer.
struct Scene3dHostState {
    world: Rc<RefCell<Scene3dWorld>>,
    mts: Scene3dMetatables,
    camera_table: RefCell<Option<Table>>,
    scene_methods: RefCell<Option<Table>>,
}

#[inline(never)]
fn host_state(ctx: &HostCtx<'_>) -> Result<Rc<Scene3dHostState>, HostError> {
    ctx.app_data::<Scene3dHostState>()
        .ok_or_else(|| host_err("scene3d host state unavailable"))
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
        let Ok(_mts) = build_metatables(&mut vm, &dummy_world) else {
            return false;
        };
        if install_globals(&mut vm).is_err() {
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
        install_globals(&mut vm)?;
        let camera_table = build_camera_table(&mut vm)?;
        let scene_table = build_scene_table(&mut vm, &camera_table)?;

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
    let consume_fn = vm.create_host_function("PointerEvent.consume", move |_ctx| {
        flag.set(true);
        Ok(0)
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

#[inline(never)]
fn make_handle_table(
    vm: &mut Vm,
    kind: &str,
    slot: u32,
    generation: u32,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    let t = vm.create_table()?;
    t.set(vm, "_kind", kind)?;
    t.set(vm, "_slot", f64::from(slot))?;
    t.set(vm, "_gen", f64::from(generation))?;
    t.set_metatable(vm, Some(mt))?;
    Ok(t)
}

fn make_entity_handle_table(
    vm: &mut Vm,
    h: Entity3dHandle,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    make_handle_table(vm, "entity", h.slot, h.generation, mt)
}

fn make_mesh_handle_table(
    vm: &mut Vm,
    h: Mesh3dHandle,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    make_handle_table(vm, "mesh", h.slot, h.generation, mt)
}

fn make_batch_handle_table(
    vm: &mut Vm,
    h: Batch3dHandle,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    make_handle_table(vm, "batch", h.slot, h.generation, mt)
}

fn make_material_handle_table(
    vm: &mut Vm,
    h: Material3dHandle,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    make_handle_table(vm, "material", h.slot, h.generation, mt)
}

fn make_light_handle_table(
    vm: &mut Vm,
    h: Light3dHandle,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    make_handle_table(vm, "light", h.slot, h.generation, mt)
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

#[inline(never)]
fn read_handle_table(vm: &mut Vm, v: &Value, expected_kind: &str) -> Option<(u32, u32)> {
    let Value::Table(t) = v else { return None };
    if t.get::<_, Option<String>>(vm, "_kind")
        .ok()
        .flatten()
        .as_deref()
        != Some(expected_kind)
    {
        return None;
    }
    let slot = t.get::<_, f64>(vm, "_slot").ok()? as u32;
    let generation = t.get::<_, f64>(vm, "_gen").ok()? as u32;
    Some((slot, generation))
}

fn read_entity_handle(vm: &mut Vm, v: &Value) -> Option<Entity3dHandle> {
    let (slot, generation) = read_handle_table(vm, v, "entity")?;
    Some(Entity3dHandle { slot, generation })
}

fn read_mesh_handle(vm: &mut Vm, v: &Value) -> Option<Mesh3dHandle> {
    let (slot, generation) = read_handle_table(vm, v, "mesh")?;
    Some(Mesh3dHandle { slot, generation })
}

fn read_batch_handle(vm: &mut Vm, v: &Value) -> Option<Batch3dHandle> {
    let (slot, generation) = read_handle_table(vm, v, "batch")?;
    Some(Batch3dHandle { slot, generation })
}

fn read_material_handle(vm: &mut Vm, v: &Value) -> Option<Material3dHandle> {
    let (slot, generation) = read_handle_table(vm, v, "material")?;
    Some(Material3dHandle { slot, generation })
}

fn read_light_handle(vm: &mut Vm, v: &Value) -> Option<Light3dHandle> {
    let (slot, generation) = read_handle_table(vm, v, "light")?;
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

#[inline(never)]
fn make_methods_metatable(
    vm: &mut Vm,
    methods_entries: &[(&str, &str, NativeHostFn)],
    eq_entry: Option<(&str, NativeHostFn)>,
) -> Result<Table, ScriptError> {
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;
    vm.register_named_fns(&methods, methods_entries)
        .map_err(vm_init_err)?;
    mt.set(vm, "__index", methods).map_err(vm_init_err)?;
    if let Some((debug_name, eq_fn)) = eq_entry {
        let f = vm.create_fn(debug_name, eq_fn).map_err(vm_init_err)?;
        mt.set(vm, "__eq", f).map_err(vm_init_err)?;
    }
    Ok(mt)
}

fn build_metatables(
    vm: &mut Vm,
    world: &Rc<RefCell<Scene3dWorld>>,
) -> Result<Scene3dMetatables, ScriptError> {
    let keys = Rc::new(Scene3dKeys::new(vm)?);
    let mat4_mt = build_mat4_metatable(vm)?;
    let quat_mt = build_quat_metatable(vm)?;
    let material_mt = build_material_metatable(vm)?;
    let mesh_mt = build_mesh_metatable(vm)?;
    let entity_mt = build_entity_metatable(vm)?;
    let batch_mt = build_batch_metatable(vm)?;
    let light_mt = build_light_metatable(vm)?;
    let model_asset_mt = build_model_asset_metatable(vm)?;
    let image_asset_mt = vm.create_table().map_err(vm_init_err)?;
    let audio_mt = build_audio_metatable(vm)?;

    let mts = Scene3dMetatables {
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
    };
    vm.set_app_data(Scene3dHostState {
        world: Rc::clone(world),
        mts: mts.clone(),
        camera_table: RefCell::new(None),
        scene_methods: RefCell::new(None),
    });
    Ok(mts)
}

fn mat4_mul(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(a) = extract_mat4_arg(ctx, 1) else {
        return Err(host_err("Mat4:mul expected Mat4"));
    };
    if let Some(b) = extract_mat4_arg(ctx, 2) {
        let res = model_math::multiply(&a, &b);
        push_mat4(ctx, res, &state.mts.mat4_mt)?;
        return Ok(1);
    }
    if let Some(p) = extract_vec3_arg(ctx, 2, &state.mts.keys) {
        ctx.push(Value::Vector(model_math::transform_point(&a, p)))?;
        return Ok(1);
    }
    Err(host_err("Mat4 multiply expected Mat4 or vector"))
}

fn mat4_invert(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(a) = extract_mat4_arg(ctx, 1) else {
        ctx.push(Value::Nil)?;
        return Ok(1);
    };
    if let Some(inv) = spatial::invert_mat4(&a) {
        push_mat4(ctx, inv, &state.mts.mat4_mt)?;
    } else {
        ctx.push(Value::Nil)?;
    }
    Ok(1)
}

fn mat4_transform_point(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(a) = extract_mat4_arg(ctx, 1) else {
        ctx.push(Value::Vector([0.0; 3]))?;
        return Ok(1);
    };
    let Some(p) = extract_vec3_arg(ctx, 2, &state.mts.keys) else {
        ctx.push(Value::Vector([0.0; 3]))?;
        return Ok(1);
    };
    ctx.push(Value::Vector(model_math::transform_point(&a, p)))?;
    Ok(1)
}

fn mat4_transform_dir(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(a) = extract_mat4_arg(ctx, 1) else {
        ctx.push(Value::Vector([0.0; 3]))?;
        return Ok(1);
    };
    let Some(v) = extract_vec3_arg(ctx, 2, &state.mts.keys) else {
        ctx.push(Value::Vector([0.0; 3]))?;
        return Ok(1);
    };
    ctx.push(Value::Vector([
        a[0] * v[0] + a[4] * v[1] + a[8] * v[2],
        a[1] * v[0] + a[5] * v[1] + a[9] * v[2],
        a[2] * v[0] + a[6] * v[1] + a[10] * v[2],
    ]))?;
    Ok(1)
}

const MAT4_EXTRA_METHODS: &[(&str, &str, NativeHostFn)] = &[
    (
        "transformPoint",
        "Mat4.transformPoint",
        mat4_transform_point,
    ),
    ("transformDir", "Mat4.transformDir", mat4_transform_dir),
];

fn build_mat4_metatable(vm: &mut Vm) -> Result<Table, ScriptError> {
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;
    let mul_fn = vm.create_fn("Mat4.mul", mat4_mul).map_err(vm_init_err)?;
    let inv_fn = vm
        .create_fn("Mat4.invert", mat4_invert)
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
    vm.register_named_fns(&methods, MAT4_EXTRA_METHODS)
        .map_err(vm_init_err)?;
    mt.set(vm, "__index", methods).map_err(vm_init_err)?;
    mt.set(vm, "__mul", mul_fn).map_err(vm_init_err)?;
    Ok(mt)
}

fn quat_mul(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(a) = extract_quat_arg(ctx, 1, keys) else {
        return Err(host_err("Quat:mul expected Quat"));
    };
    if let Some(b) = extract_quat_arg(ctx, 2, keys) {
        push_quat(ctx, quat::mul(a, b), keys, &state.mts.quat_mt)?;
        return Ok(1);
    }
    if let Some(p) = extract_vec3_arg(ctx, 2, keys) {
        ctx.push(Value::Vector(quat::rotate_vec(a, p)))?;
        return Ok(1);
    }
    Err(host_err("Quat multiply expected Quat or vector"))
}

fn quat_normalize(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let q = extract_quat_arg(ctx, 1, keys).unwrap_or(quat::IDENTITY);
    push_quat(ctx, quat::normalize(q), keys, &state.mts.quat_mt)?;
    Ok(1)
}

fn quat_inverse(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let q = extract_quat_arg(ctx, 1, keys).unwrap_or(quat::IDENTITY);
    push_quat(ctx, quat::inverse(q), keys, &state.mts.quat_mt)?;
    Ok(1)
}

fn quat_rotate(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let q = extract_quat_arg(ctx, 1, keys).unwrap_or(quat::IDENTITY);
    let v = extract_vec3_arg(ctx, 2, keys).unwrap_or([0.0; 3]);
    ctx.push(Value::Vector(quat::rotate_vec(q, v)))?;
    Ok(1)
}

fn quat_to_euler(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let q = extract_quat_arg(ctx, 1, &state.mts.keys).unwrap_or(quat::IDENTITY);
    ctx.push(Value::Vector(quat::to_euler_yxz(q)))?;
    Ok(1)
}

fn quat_to_matrix(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let q = extract_quat_arg(ctx, 1, &state.mts.keys).unwrap_or(quat::IDENTITY);
    push_mat4(ctx, quat::to_matrix(q), &state.mts.mat4_mt)?;
    Ok(1)
}

const QUAT_EXTRA_METHODS: &[(&str, &str, NativeHostFn)] = &[
    ("normalize", "Quat.normalize", quat_normalize),
    ("inverse", "Quat.inverse", quat_inverse),
    ("rotate", "Quat.rotate", quat_rotate),
    ("toEuler", "Quat.toEuler", quat_to_euler),
    ("toMatrix", "Quat.toMatrix", quat_to_matrix),
];

fn build_quat_metatable(vm: &mut Vm) -> Result<Table, ScriptError> {
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;
    let mul_fn = vm.create_fn("Quat.mul", quat_mul).map_err(vm_init_err)?;
    methods
        .set(vm, "mul", mul_fn.clone())
        .map_err(vm_init_err)?;
    vm.register_named_fns(&methods, QUAT_EXTRA_METHODS)
        .map_err(vm_init_err)?;
    mt.set(vm, "__index", methods).map_err(vm_init_err)?;
    mt.set(vm, "__mul", mul_fn).map_err(vm_init_err)?;
    Ok(mt)
}

fn material_clone(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_material_handle(ctx, v)) else {
        return Err(host_err("Material3D:clone invalid handle"));
    };
    let new_h = state
        .world
        .borrow_mut()
        .clone_material(h)
        .map_err(host_err)?;
    let t =
        make_material_handle_table(ctx, new_h, &state.mts.material_mt).map_err(HostError::from)?;
    ctx.push(Value::Table(t))?;
    Ok(1)
}

fn material_set(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(h) = read_material_handle_arg(ctx, 1, keys) else {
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
            let w = state.world.borrow();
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
                if let Some(v) = extract_vec3_arg_raw(ctx, 3, keys) {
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
                if let Some(v) = extract_vec3_arg_raw(ctx, 3, keys).or_else(|| {
                    extract_color_rgba_arg_raw(ctx, 3, keys).map(|c| [c[0], c[1], c[2]])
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
                if let Some(c) = extract_color_rgba_arg_raw(ctx, 3, keys) {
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
                if let Some(c) = extract_color_rgba_arg_raw(ctx, 3, keys) {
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
        state
            .world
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
                    .or_else(|| extract_color_rgba(ctx, &raw_val).map(|c| [c[0], c[1], c[2]]))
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
        state
            .world
            .borrow_mut()
            .set_material_uniform(h, &field, uniform_val)
            .map_err(host_err)?;
    }
    Ok(0)
}

fn material_set_texture(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_material_handle(ctx, v)) else {
        return Ok(0);
    };
    let Some(slot_name) = val_string(ctx, args.0.get(1)) else {
        return Err(host_err("Material3D:setTexture expected slot name string"));
    };
    let binding_opt = {
        let w = state.world.borrow();
        if !w.material_alive(h) {
            return Ok(0);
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
    let mut w = state.world.borrow_mut();
    if !w.material_alive(h) {
        return Ok(0);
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
    Ok(0)
}

fn material_set_alpha_mode(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_material_handle(ctx, v)) else {
        return Ok(0);
    };
    let mode = val_string(ctx, args.0.get(1));
    let mut w = state.world.borrow_mut();
    if !w.material_alive(h) {
        return Ok(0);
    }
    w.materials[h.slot as usize].alpha_mode_override = match mode.as_deref() {
        Some("opaque") => Some(0),
        Some("mask") => Some(1),
        Some("blend") => Some(2),
        Some("add") => Some(3),
        _ => None,
    };
    w.dirty_render = true;
    Ok(0)
}

fn material_set_double_sided(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_material_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    let ds = ctx.arg_bool(2);
    let mut w = state.world.borrow_mut();
    if !w.material_alive(h) {
        return Ok(0);
    }
    w.materials[h.slot as usize].double_sided_override = ds;
    w.dirty_render = true;
    Ok(0)
}

fn material_eq(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let a = read_material_handle_arg(ctx, 1, &state.mts.keys);
    let b = read_material_handle_arg(ctx, 2, &state.mts.keys);
    ctx.push(a.is_some() && a == b)?;
    Ok(1)
}

fn material_alive(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_material_handle_arg(ctx, 1, &state.mts.keys) else {
        ctx.push(false)?;
        return Ok(1);
    };
    ctx.push(state.world.borrow().material_alive(h))?;
    Ok(1)
}

fn material_destroy(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    if let Some(h) = args.0.first().and_then(|v| read_material_handle(ctx, v)) {
        let mut w = state.world.borrow_mut();
        w.input_owned_materials.retain(|_, v| *v != h);
        w.destroy_material(h);
    }
    Ok(0)
}

const MATERIAL_METHODS: &[(&str, &str, NativeHostFn)] = &[
    ("alive", "Material3D.alive", material_alive),
    ("destroy", "Material3D.destroy", material_destroy),
    ("clone", "Material3D.clone", material_clone),
    ("set", "Material3D.set", material_set),
    ("setTexture", "Material3D.setTexture", material_set_texture),
    (
        "setAlphaMode",
        "Material3D.setAlphaMode",
        material_set_alpha_mode,
    ),
    (
        "setDoubleSided",
        "Material3D.setDoubleSided",
        material_set_double_sided,
    ),
];

fn build_material_metatable(vm: &mut Vm) -> Result<Table, ScriptError> {
    make_methods_metatable(vm, MATERIAL_METHODS, Some(("Material3D.__eq", material_eq)))
}

fn mesh_update_positions(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_mesh_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    if ctx.top() < 2 {
        return Err(host_err("Mesh3D:updatePositions missing positions"));
    }
    let max_verts = {
        let w = state.world.borrow();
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
    state
        .world
        .borrow_mut()
        .update_mesh_positions(h, &positions, recompute)
        .map_err(host_err)?;
    Ok(0)
}

fn mesh_bounds(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let (min_v, max_v) = read_mesh_handle_arg(ctx, 1, keys)
        .map(|h| {
            let w = state.world.borrow();
            if w.mesh_alive(h) {
                let b = w.meshes[h.slot as usize].bounds;
                (b.min, b.max)
            } else {
                ([0.0; 3], [0.0; 3])
            }
        })
        .unwrap_or(([0.0; 3], [0.0; 3]));
    push_bounds(ctx, min_v, max_v, keys)?;
    Ok(1)
}

fn mesh_vertex_count(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let count = read_mesh_handle_arg(ctx, 1, &state.mts.keys).map_or(0.0, |h| {
        let w = state.world.borrow();
        if w.mesh_alive(h) {
            w.meshes[h.slot as usize].mesh.vertices.len() as f64
        } else {
            0.0
        }
    });
    ctx.push(count)?;
    Ok(1)
}

fn mesh_triangle_count(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let count = read_mesh_handle_arg(ctx, 1, &state.mts.keys).map_or(0.0, |h| {
        let w = state.world.borrow();
        if w.mesh_alive(h) {
            (w.meshes[h.slot as usize].mesh.indices.len() / 3) as f64
        } else {
            0.0
        }
    });
    ctx.push(count)?;
    Ok(1)
}

fn mesh_eq(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let a = read_mesh_handle_arg(ctx, 1, &state.mts.keys);
    let b = read_mesh_handle_arg(ctx, 2, &state.mts.keys);
    ctx.push(a.is_some() && a == b)?;
    Ok(1)
}

fn mesh_alive(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let alive = read_mesh_handle_arg(ctx, 1, &state.mts.keys)
        .is_some_and(|h| state.world.borrow().mesh_alive(h));
    ctx.push(alive)?;
    Ok(1)
}

fn mesh_destroy(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    if let Some(h) = args.0.first().and_then(|v| read_mesh_handle(ctx, v)) {
        state.world.borrow_mut().destroy_mesh(h);
    }
    Ok(0)
}

const MESH_METHODS: &[(&str, &str, NativeHostFn)] = &[
    ("alive", "Mesh3D.alive", mesh_alive),
    ("destroy", "Mesh3D.destroy", mesh_destroy),
    (
        "updatePositions",
        "Mesh3D.updatePositions",
        mesh_update_positions,
    ),
    ("bounds", "Mesh3D.bounds", mesh_bounds),
    ("vertexCount", "Mesh3D.vertexCount", mesh_vertex_count),
    ("triangleCount", "Mesh3D.triangleCount", mesh_triangle_count),
];

fn build_mesh_metatable(vm: &mut Vm) -> Result<Table, ScriptError> {
    make_methods_metatable(vm, MESH_METHODS, Some(("Mesh3D.__eq", mesh_eq)))
}

fn entity_eq(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let a = read_entity_handle_arg(ctx, 1, &state.mts.keys);
    let b = read_entity_handle_arg(ctx, 2, &state.mts.keys);
    ctx.push(a.is_some() && a == b)?;
    Ok(1)
}

fn entity_alive(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let alive = read_entity_handle_arg(ctx, 1, &state.mts.keys)
        .is_some_and(|h| state.world.borrow().entity_alive(h));
    ctx.push(alive)?;
    Ok(1)
}

fn entity_destroy(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    if let Some(h) = read_entity_handle_arg(ctx, 1, &state.mts.keys) {
        state.world.borrow_mut().destroy_entity(h);
    }
    Ok(0)
}

fn entity_set_parent(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(child) = read_entity_handle_arg(ctx, 1, keys) else {
        return Ok(0);
    };
    let parent = if ctx.top() < 2 || ctx.arg_is_nil(2) {
        None
    } else {
        Some(
            read_entity_handle_arg(ctx, 2, keys)
                .ok_or_else(|| host_err("Entity3D:setParent expected Entity3D or nil"))?,
        )
    };
    state
        .world
        .borrow_mut()
        .set_entity_parent(child, parent)
        .map_err(host_err)?;
    Ok(0)
}

fn entity_set_position(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(h) = read_entity_handle_arg(ctx, 1, keys) else {
        return Ok(0);
    };
    let pos = if ctx.top() >= 4 {
        match (arg_f32(ctx, 2), arg_f32(ctx, 3), arg_f32(ctx, 4)) {
            (Some(x), Some(y), Some(z)) => Some([x, y, z]),
            _ => None,
        }
    } else {
        extract_vec3_arg(ctx, 2, keys)
    };
    let Some(pos) = pos else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    if w.entity_alive(h) {
        let i = h.slot as usize;
        w.local_pos[i] = pos;
        w.dirty_world[i] = true;
        w.dirty_transforms = true;
        w.dirty_render = true;
    }
    Ok(0)
}

fn entity_position(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let pos = read_entity_handle_arg(ctx, 1, &state.mts.keys).map_or([0.0; 3], |h| {
        let w = state.world.borrow();
        if w.entity_alive(h) {
            w.local_pos[h.slot as usize]
        } else {
            [0.0; 3]
        }
    });
    ctx.push(Value::Vector(pos))?;
    Ok(1)
}

fn entity_set_rotation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(h) = read_entity_handle_arg(ctx, 1, keys) else {
        return Ok(0);
    };
    let Some(q) = extract_quat_arg(ctx, 2, keys) else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    if w.entity_alive(h) {
        let i = h.slot as usize;
        w.local_rot[i] = q;
        w.dirty_world[i] = true;
        w.dirty_transforms = true;
        w.dirty_render = true;
    }
    Ok(0)
}

fn entity_rotation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let q = read_entity_handle_arg(ctx, 1, keys)
        .and_then(|h| {
            let w = state.world.borrow();
            w.entity_alive(h).then(|| w.local_rot[h.slot as usize])
        })
        .unwrap_or(quat::IDENTITY);
    push_quat(ctx, q, keys, &state.mts.quat_mt)?;
    Ok(1)
}

fn entity_set_euler(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(h) = read_entity_handle_arg(ctx, 1, keys) else {
        return Ok(0);
    };
    let euler = if ctx.top() >= 4 {
        match (arg_f32(ctx, 2), arg_f32(ctx, 3), arg_f32(ctx, 4)) {
            (Some(rx), Some(ry), Some(rz)) => Some([rx, ry, rz]),
            _ => None,
        }
    } else {
        extract_vec3_arg(ctx, 2, keys)
    };
    let Some([rx, ry, rz]) = euler else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    if w.entity_alive(h) {
        let i = h.slot as usize;
        w.local_rot[i] = quat::from_euler_yxz(rx, ry, rz);
        w.dirty_world[i] = true;
        w.dirty_transforms = true;
        w.dirty_render = true;
    }
    Ok(0)
}

fn entity_set_scale(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(h) = read_entity_handle_arg(ctx, 1, keys) else {
        return Ok(0);
    };
    let scale = if ctx.top() >= 4 {
        match (arg_f32(ctx, 2), arg_f32(ctx, 3), arg_f32(ctx, 4)) {
            (Some(x), Some(y), Some(z)) => Some([x, y, z]),
            _ => None,
        }
    } else {
        extract_scale_arg(ctx, 2, keys)
    };
    let Some(scale) = scale else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    if w.entity_alive(h) {
        let i = h.slot as usize;
        w.local_scale[i] = scale;
        w.dirty_world[i] = true;
        w.dirty_transforms = true;
        w.dirty_render = true;
    }
    Ok(0)
}

fn entity_scale(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let scale = read_entity_handle_arg(ctx, 1, &state.mts.keys).map_or([1.0; 3], |h| {
        let w = state.world.borrow();
        if w.entity_alive(h) {
            w.local_scale[h.slot as usize]
        } else {
            [1.0; 3]
        }
    });
    ctx.push(Value::Vector(scale))?;
    Ok(1)
}

fn entity_look_at(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(h) = read_entity_handle_arg(ctx, 1, keys) else {
        return Ok(0);
    };
    let Some(target) = extract_vec3_arg(ctx, 2, keys) else {
        return Ok(0);
    };
    let up = extract_vec3_arg(ctx, 3, keys).unwrap_or([0.0, 1.0, 0.0]);
    let mut w = state.world.borrow_mut();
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
}

fn entity_world_position(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let pos = read_entity_handle_arg(ctx, 1, &state.mts.keys).map_or([0.0; 3], |h| {
        let mut w = state.world.borrow_mut();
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
}

fn entity_world_matrix(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let m = read_entity_handle_arg(ctx, 1, &state.mts.keys)
        .map(|h| {
            let mut w = state.world.borrow_mut();
            if w.entity_alive(h) {
                w.update_world_transforms();
                w.world_matrix[h.slot as usize]
            } else {
                model_math::IDENTITY
            }
        })
        .unwrap_or(model_math::IDENTITY);
    push_mat4(ctx, m, &state.mts.mat4_mt)?;
    Ok(1)
}

fn entity_world_bounds(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let (bmin, bmax) = read_entity_handle_arg(ctx, 1, keys)
        .map(|h| {
            let mut w = state.world.borrow_mut();
            if w.entity_alive(h) {
                w.entity_world_aabb(h.slot as usize)
            } else {
                ([0.0; 3], [0.0; 3])
            }
        })
        .unwrap_or(([0.0; 3], [0.0; 3]));
    push_bounds(ctx, bmin, bmax, keys)?;
    Ok(1)
}

fn entity_set_visible(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_entity_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    let vis = ctx.arg_bool(2).unwrap_or(true);
    let mut w = state.world.borrow_mut();
    if w.entity_alive(h) {
        w.visible[h.slot as usize] = vis;
        w.dirty_render = true;
    }
    Ok(0)
}

fn entity_visible(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let vis = read_entity_handle_arg(ctx, 1, &state.mts.keys).is_some_and(|h| {
        let w = state.world.borrow();
        w.entity_alive(h) && w.visible[h.slot as usize]
    });
    ctx.push(vis)?;
    Ok(1)
}

fn entity_set_cast_shadow(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_entity_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    let v = ctx.arg_bool(2).unwrap_or(true);
    let mut w = state.world.borrow_mut();
    if w.entity_alive(h) {
        w.cast_shadow[h.slot as usize] = v;
        w.dirty_render = true;
    }
    Ok(0)
}

fn entity_set_receive_shadow(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_entity_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    let v = ctx.arg_bool(2).unwrap_or(true);
    let mut w = state.world.borrow_mut();
    if w.entity_alive(h) {
        w.receive_shadow[h.slot as usize] = v;
        w.dirty_render = true;
    }
    Ok(0)
}

fn entity_set_tag(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
        return Ok(0);
    };
    let tag = val_string(ctx, args.0.get(1)).unwrap_or_default();
    state
        .world
        .borrow_mut()
        .set_entity_tag(h, tag)
        .map_err(host_err)?;
    Ok(0)
}

fn entity_tag(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let tag = args
        .0
        .first()
        .and_then(|v| read_entity_handle(ctx, v))
        .map(|h| {
            let w = state.world.borrow();
            if w.entity_alive(h) {
                w.tags[h.slot as usize].clone()
            } else {
                String::new()
            }
        })
        .unwrap_or_default();
    ctx.push(tag)?;
    Ok(1)
}

fn entity_set_layer_mask(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_entity_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    let mask = arg_f64_finite(ctx, 2).unwrap_or(1.0) as u32;
    let mut w = state.world.borrow_mut();
    if w.entity_alive(h) {
        w.layer_mask[h.slot as usize] = mask;
    }
    Ok(0)
}

fn entity_layer_mask(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let mask = read_entity_handle_arg(ctx, 1, &state.mts.keys).map_or(0.0, |h| {
        let w = state.world.borrow();
        if w.entity_alive(h) {
            f64::from(w.layer_mask[h.slot as usize])
        } else {
            0.0
        }
    });
    ctx.push(mask)?;
    Ok(1)
}

fn entity_set_collider(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
        return Ok(0);
    };
    let kind = match val_string(ctx, args.0.get(1)).as_deref() {
        Some("none") => ColliderKind::None,
        Some("sphere") => ColliderKind::Sphere,
        Some("mesh") => ColliderKind::Mesh,
        _ => ColliderKind::Aabb,
    };
    let mut w = state.world.borrow_mut();
    if w.entity_alive(h) {
        w.collider[h.slot as usize] = kind;
    }
    Ok(0)
}

fn entity_set_material(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
        return Ok(0);
    };
    let mh = match args.0.get(1) {
        None | Some(Value::Nil) => None,
        Some(v) => read_material_handle(ctx, v),
    };
    let slot_arg = args.0.get(2);
    let mut w = state.world.borrow_mut();
    if !w.entity_alive(h) {
        return Ok(0);
    }
    let i = h.slot as usize;
    const MAX_ENTITY_SLOT_OVERRIDES: usize = 64;
    let slot_idx_opt = match slot_arg {
        Some(Value::Number(n)) if n.is_finite() && *n >= 0.0 => Some(*n as usize),
        Some(Value::Integer(n)) if *n >= 0 => Some(*n as usize),
        _ => None,
    };
    if let Some(sidx) = slot_idx_opt {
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
                    w.named_slot_materials[i].retain(|_, (prev_idx, _)| *prev_idx != Some(sidx));
                    w.slot_materials[i].insert(sidx, m);
                }
            } else {
                w.named_slot_materials[i].retain(|_, (prev_idx, _)| *prev_idx != Some(sidx));
                w.slot_materials[i].remove(&sidx);
            }
        }
    } else {
        match slot_arg {
            None | Some(Value::Nil) => {
                w.default_material[i] = mh;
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
    }
    w.dirty_render = true;
    Ok(0)
}

fn entity_set_tint(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(h) = read_entity_handle_arg(ctx, 1, keys) else {
        return Ok(0);
    };
    let Some(rgba) = extract_color_linear_rgba_arg(ctx, 2, keys) else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    if w.entity_alive(h) {
        w.tint[h.slot as usize] = rgba;
        w.dirty_render = true;
    }
    Ok(0)
}

fn entity_play_clip(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
        return Ok(0);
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
    let mut w = state.world.borrow_mut();
    if !w.entity_alive(h) {
        return Ok(0);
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
    Ok(0)
}

fn entity_stop_clip(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    if w.entity_alive(h)
        && let Some(anim) = w.anim_state[h.slot as usize].as_mut()
    {
        anim.playing = false;
        w.dirty_render = true;
    }
    Ok(0)
}

fn entity_set_clip_time(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
        return Ok(0);
    };
    let Some(t) = val_f32(args.0.get(1)) else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    if w.entity_alive(h) {
        let i = h.slot as usize;
        let anim = w.anim_state[i].get_or_insert_with(EntityAnimState::default);
        anim.time = t.max(0.0);
        w.dirty_world[i] = true;
        w.dirty_transforms = true;
        w.dirty_render = true;
    }
    Ok(0)
}

fn entity_set_clip_speed(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
        return Ok(0);
    };
    let Some(s) = val_f32(args.0.get(1)) else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    if w.entity_alive(h) {
        let i = h.slot as usize;
        let anim = w.anim_state[i].get_or_insert_with(EntityAnimState::default);
        anim.speed = s;
    }
    Ok(0)
}

fn entity_clip_duration(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
        ctx.push(0.0f64)?;
        return Ok(1);
    };
    let clip_name = val_string(ctx, args.0.get(1));
    let dur = {
        let w = state.world.borrow();
        if !w.entity_alive(h) {
            0.0
        } else {
            let i = h.slot as usize;
            if let EntityGeometrySource::Model { asset_id, .. } = w.source[i] {
                let reg = w.registry.borrow();
                if let Some(asset) = reg.models_by_id.get(&asset_id) {
                    if let Some(name) = clip_name {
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
                    }
                } else {
                    0.0
                }
            } else {
                0.0
            }
        }
    };
    ctx.push(f64::from(dur))?;
    Ok(1)
}

fn entity_set_morph_weight(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
        return Ok(0);
    };
    let Some(weight) = val_f32(args.0.get(2)) else {
        return Ok(0);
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
    let mut w = state.world.borrow_mut();
    if !w.entity_alive(h) {
        return Ok(0);
    }
    let i = h.slot as usize;
    let ov = if let Some(idx) = arg1_idx {
        if idx >= nux_model3d::MAX_MORPH_TARGETS_PER_PRIMITIVE {
            return Ok(0);
        }
        nux_model3d::MorphWeightOverride::Index(idx, weight)
    } else if let Some(name) = arg1_name {
        if name.is_empty() || name.len() > 256 {
            return Ok(0);
        }
        nux_model3d::MorphWeightOverride::Named(name, weight)
    } else {
        return Ok(0);
    };
    let anim = w.anim_state[i].get_or_insert_with(EntityAnimState::default);
    match &ov {
        nux_model3d::MorphWeightOverride::Index(idx, _) => {
            anim.morph_overrides.retain(
                |e| !matches!(e, nux_model3d::MorphWeightOverride::Index(k, _) if k == idx),
            );
        }
        nux_model3d::MorphWeightOverride::Named(name, _) => {
            anim.morph_overrides.retain(
                |e| !matches!(e, nux_model3d::MorphWeightOverride::Named(n, _) if n == name),
            );
        }
    }
    if anim.morph_overrides.len() >= nux_model3d::MAX_MORPH_TARGETS_PER_PRIMITIVE {
        return Ok(0);
    }
    anim.morph_overrides.push(ov);
    w.dirty_world[i] = true;
    w.anim_bounds_dirty[i] = true;
    w.dirty_transforms = true;
    w.dirty_render = true;
    Ok(0)
}

fn entity_set_bone_rotation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
        return Ok(0);
    };
    let Some(bone_name) = val_string(ctx, args.0.get(1)) else {
        return Ok(0);
    };
    let Some(q) = args.0.get(2).and_then(|v| extract_quat(ctx, v)) else {
        return Ok(0);
    };
    set_entity_bone_override(&mut state.world.borrow_mut(), h, &bone_name, q);
    Ok(0)
}

fn entity_set_bone_euler(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
        return Ok(0);
    };
    let Some(bone_name) = val_string(ctx, args.0.get(1)) else {
        return Ok(0);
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
        return Ok(0);
    };
    let q = quat::from_euler_yxz(rx, ry, rz);
    set_entity_bone_override(&mut state.world.borrow_mut(), h, &bone_name, q);
    Ok(0)
}

fn entity_clear_bone_override(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_entity_handle(ctx, v)) else {
        return Ok(0);
    };
    let bone_name = val_string(ctx, args.0.get(1));
    let mut w = state.world.borrow_mut();
    if !w.entity_alive(h) {
        return Ok(0);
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
    Ok(0)
}

const ENTITY_METHODS: &[(&str, &str, NativeHostFn)] = &[
    ("alive", "Entity3D.alive", entity_alive),
    ("destroy", "Entity3D.destroy", entity_destroy),
    ("setParent", "Entity3D.setParent", entity_set_parent),
    ("setPosition", "Entity3D.setPosition", entity_set_position),
    ("position", "Entity3D.position", entity_position),
    ("setRotation", "Entity3D.setRotation", entity_set_rotation),
    ("rotation", "Entity3D.rotation", entity_rotation),
    ("setEuler", "Entity3D.setEuler", entity_set_euler),
    ("setScale", "Entity3D.setScale", entity_set_scale),
    ("scale", "Entity3D.scale", entity_scale),
    ("lookAt", "Entity3D.lookAt", entity_look_at),
    (
        "worldPosition",
        "Entity3D.worldPosition",
        entity_world_position,
    ),
    ("worldMatrix", "Entity3D.worldMatrix", entity_world_matrix),
    ("worldBounds", "Entity3D.worldBounds", entity_world_bounds),
    ("setVisible", "Entity3D.setVisible", entity_set_visible),
    ("visible", "Entity3D.visible", entity_visible),
    (
        "setCastShadow",
        "Entity3D.setCastShadow",
        entity_set_cast_shadow,
    ),
    (
        "setReceiveShadow",
        "Entity3D.setReceiveShadow",
        entity_set_receive_shadow,
    ),
    ("setTag", "Entity3D.setTag", entity_set_tag),
    ("tag", "Entity3D.tag", entity_tag),
    ("setCollider", "Entity3D.setCollider", entity_set_collider),
    ("setMaterial", "Entity3D.setMaterial", entity_set_material),
    ("setTint", "Entity3D.setTint", entity_set_tint),
    ("playClip", "Entity3D.playClip", entity_play_clip),
    ("stopClip", "Entity3D.stopClip", entity_stop_clip),
    ("setClipTime", "Entity3D.setClipTime", entity_set_clip_time),
    (
        "setClipSpeed",
        "Entity3D.setClipSpeed",
        entity_set_clip_speed,
    ),
    (
        "clipDuration",
        "Entity3D.clipDuration",
        entity_clip_duration,
    ),
    (
        "setMorphWeight",
        "Entity3D.setMorphWeight",
        entity_set_morph_weight,
    ),
    (
        "setBoneRotation",
        "Entity3D.setBoneRotation",
        entity_set_bone_rotation,
    ),
    (
        "setBoneEuler",
        "Entity3D.setBoneEuler",
        entity_set_bone_euler,
    ),
    (
        "clearBoneOverride",
        "Entity3D.clearBoneOverride",
        entity_clear_bone_override,
    ),
];

fn build_entity_metatable(vm: &mut Vm) -> Result<Table, ScriptError> {
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;
    vm.register_named_fns(&methods, ENTITY_METHODS)
        .map_err(vm_init_err)?;

    let set_layer_fn = vm
        .create_fn("Entity3D.setLayerMask", entity_set_layer_mask)
        .map_err(vm_init_err)?;
    let get_layer_fn = vm
        .create_fn("Entity3D.layerMask", entity_layer_mask)
        .map_err(vm_init_err)?;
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

    let eq_fn = vm
        .create_fn("Entity3D.__eq", entity_eq)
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

fn batch_set_count(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_batch_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    let count = arg_f64_finite(ctx, 2).unwrap_or(0.0).max(0.0) as usize;
    let mut w = state.world.borrow_mut();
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
}

fn batch_count(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let count = read_batch_handle_arg(ctx, 1, &state.mts.keys).map_or(0.0, |h| {
        let w = state.world.borrow();
        if w.batch_alive(h) {
            w.batches[h.slot as usize].active_count as f64
        } else {
            0.0
        }
    });
    ctx.push(count)?;
    Ok(1)
}

fn batch_max_count(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let max_c = read_batch_handle_arg(ctx, 1, &state.mts.keys).map_or(0.0, |h| {
        let w = state.world.borrow();
        if w.batch_alive(h) {
            w.batches[h.slot as usize].max_count as f64
        } else {
            0.0
        }
    });
    ctx.push(max_c)?;
    Ok(1)
}

fn batch_set_transform(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(h) = read_batch_handle_arg(ctx, 1, keys) else {
        return Ok(0);
    };
    let Some(idx_f) = arg_f64_finite(ctx, 2) else {
        return Err(host_err("InstanceBatch3D:setTransform invalid index"));
    };
    if idx_f < 0.0 {
        return Err(host_err("InstanceBatch3D:setTransform index out of bounds"));
    }
    let idx = idx_f as usize;
    let pos = extract_vec3_arg(ctx, 3, keys)
        .ok_or_else(|| host_err("InstanceBatch3D:setTransform expected finite pos"))?;
    let rot = if ctx.top() < 4 || ctx.arg_is_nil(4) {
        quat::IDENTITY
    } else {
        extract_quat_arg(ctx, 4, keys)
            .or_else(|| {
                extract_vec3_arg(ctx, 4, keys).map(|[rx, ry, rz]| quat::from_euler_yxz(rx, ry, rz))
            })
            .unwrap_or(quat::IDENTITY)
    };
    let scale = if ctx.top() < 5 || ctx.arg_is_nil(5) {
        [1.0; 3]
    } else {
        extract_scale_arg(ctx, 5, keys).unwrap_or([1.0; 3])
    };
    let m = model_math::trs(pos, rot, scale);
    let mut w = state.world.borrow_mut();
    if w.batch_alive(h) {
        w.batches[h.slot as usize]
            .write_matrix(idx, &m)
            .map_err(host_err)?;
        w.dirty_render = true;
    }
    Ok(0)
}

fn batch_set_matrix(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_batch_handle_arg(ctx, 1, &state.mts.keys) else {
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
    let mut w = state.world.borrow_mut();
    if w.batch_alive(h) {
        w.batches[h.slot as usize]
            .write_matrix(idx_f as usize, &m)
            .map_err(host_err)?;
        w.dirty_render = true;
    }
    Ok(0)
}

fn batch_set_color(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(h) = read_batch_handle_arg(ctx, 1, keys) else {
        return Ok(0);
    };
    let Some(idx_f) = arg_f64_finite(ctx, 2) else {
        return Err(host_err("InstanceBatch3D:setColor invalid index"));
    };
    if idx_f < 0.0 {
        return Err(host_err("InstanceBatch3D:setColor index out of bounds"));
    }
    let rgba = extract_color_linear_rgba_arg(ctx, 3, keys)
        .ok_or_else(|| host_err("InstanceBatch3D:setColor expected Color"))?;
    let mut w = state.world.borrow_mut();
    if w.batch_alive(h) {
        w.batches[h.slot as usize]
            .write_color(idx_f as usize, rgba)
            .map_err(host_err)?;
        w.dirty_render = true;
    }
    Ok(0)
}

fn batch_set_custom(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_batch_handle_arg(ctx, 1, &state.mts.keys) else {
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
    let mut w = state.world.borrow_mut();
    if w.batch_alive(h) {
        w.batches[h.slot as usize]
            .write_custom(idx_f as usize, [x, y, z, w_val])
            .map_err(host_err)?;
        w.dirty_render = true;
    }
    Ok(0)
}

fn batch_write_buffer(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_batch_handle_arg(ctx, 1, &state.mts.keys) else {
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
            let w = state.world.borrow();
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
        let mut w = state.world.borrow_mut();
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
}

fn batch_set_material(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(h) = read_batch_handle_arg(ctx, 1, keys) else {
        return Ok(0);
    };
    let mh = if ctx.top() < 2 || ctx.arg_is_nil(2) {
        None
    } else {
        read_material_handle_arg(ctx, 2, keys)
    };
    let mut w = state.world.borrow_mut();
    if w.batch_alive(h) {
        w.batches[h.slot as usize].material = mh;
        w.dirty_render = true;
    }
    Ok(0)
}

fn batch_set_visible(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_batch_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    let vis = ctx.arg_bool(2).unwrap_or(true);
    let mut w = state.world.borrow_mut();
    if w.batch_alive(h) {
        w.batches[h.slot as usize].visible = vis;
        w.dirty_render = true;
    }
    Ok(0)
}

fn batch_set_cast_shadow(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_batch_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    let cs = ctx.arg_bool(2).unwrap_or(true);
    let mut w = state.world.borrow_mut();
    if w.batch_alive(h) {
        w.batches[h.slot as usize].cast_shadow = cs;
        w.dirty_render = true;
    }
    Ok(0)
}

fn batch_destroy(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    if let Some(h) = args.0.first().and_then(|v| read_batch_handle(ctx, v)) {
        state.world.borrow_mut().destroy_batch(h);
    }
    Ok(0)
}

const BATCH_METHODS: &[(&str, &str, NativeHostFn)] = &[
    ("setCount", "InstanceBatch3D.setCount", batch_set_count),
    ("count", "InstanceBatch3D.count", batch_count),
    ("maxCount", "InstanceBatch3D.maxCount", batch_max_count),
    (
        "setTransform",
        "InstanceBatch3D.setTransform",
        batch_set_transform,
    ),
    ("setMatrix", "InstanceBatch3D.setMatrix", batch_set_matrix),
    ("setColor", "InstanceBatch3D.setColor", batch_set_color),
    ("setCustom", "InstanceBatch3D.setCustom", batch_set_custom),
    (
        "writeBuffer",
        "InstanceBatch3D.writeBuffer",
        batch_write_buffer,
    ),
    (
        "setMaterial",
        "InstanceBatch3D.setMaterial",
        batch_set_material,
    ),
    (
        "setVisible",
        "InstanceBatch3D.setVisible",
        batch_set_visible,
    ),
    (
        "setCastShadow",
        "InstanceBatch3D.setCastShadow",
        batch_set_cast_shadow,
    ),
    ("destroy", "InstanceBatch3D.destroy", batch_destroy),
];

fn build_batch_metatable(vm: &mut Vm) -> Result<Table, ScriptError> {
    make_methods_metatable(vm, BATCH_METHODS, None)
}

fn light_set_position(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
        return Ok(0);
    };
    let Some(p) = args.0.get(1).and_then(|v| extract_vec3(ctx, v)) else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    if w.light_alive(h) {
        w.lights[h.slot as usize].position = p;
        w.dirty_render = true;
    }
    Ok(0)
}

fn light_set_direction(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
        return Ok(0);
    };
    let Some(d) = args.0.get(1).and_then(|v| extract_vec3(ctx, v)) else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    if w.light_alive(h) {
        w.lights[h.slot as usize].direction = d;
        w.dirty_render = true;
    }
    Ok(0)
}

fn light_set_color(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
        return Ok(0);
    };
    let Some(rgb) = args.0.get(1).and_then(|v| extract_color_linear_rgb(ctx, v)) else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    if w.light_alive(h) {
        w.lights[h.slot as usize].color = rgb;
        w.dirty_render = true;
    }
    Ok(0)
}

fn light_set_intensity(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
        return Ok(0);
    };
    let Some(v) = val_f32(args.0.get(1)) else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    if w.light_alive(h) {
        w.lights[h.slot as usize].intensity = v.max(0.0);
        w.dirty_render = true;
    }
    Ok(0)
}

fn light_set_range(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
        return Ok(0);
    };
    let Some(v) = val_f32(args.0.get(1)) else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    if w.light_alive(h) {
        w.lights[h.slot as usize].range = v.max(0.01);
        w.dirty_render = true;
    }
    Ok(0)
}

fn light_set_angles(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
        return Ok(0);
    };
    let inner = val_f32(args.0.get(1)).unwrap_or(20.0).clamp(0.1, 89.0);
    let outer = val_f32(args.0.get(2)).unwrap_or(35.0).clamp(inner, 89.5);
    let mut w = state.world.borrow_mut();
    if w.light_alive(h) {
        let l = &mut w.lights[h.slot as usize];
        l.inner_angle_deg = inner;
        l.outer_angle_deg = outer;
        w.dirty_render = true;
    }
    Ok(0)
}

fn light_set_cast_shadow(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
        return Ok(0);
    };
    let v = val_bool(args.0.get(1)).unwrap_or(false);
    let mut w = state.world.borrow_mut();
    if w.light_alive(h) {
        w.lights[h.slot as usize].cast_shadow = v;
        w.dirty_render = true;
    }
    Ok(0)
}

fn light_set_enabled(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) else {
        return Ok(0);
    };
    let v = val_bool(args.0.get(1)).unwrap_or(true);
    let mut w = state.world.borrow_mut();
    if w.light_alive(h) {
        w.lights[h.slot as usize].enabled = v;
        w.dirty_render = true;
    }
    Ok(0)
}

fn light_destroy(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    if let Some(h) = args.0.first().and_then(|v| read_light_handle(ctx, v)) {
        state.world.borrow_mut().destroy_light(h);
    }
    Ok(0)
}

const LIGHT_METHODS: &[(&str, &str, NativeHostFn)] = &[
    ("setPosition", "Light3D.setPosition", light_set_position),
    ("setDirection", "Light3D.setDirection", light_set_direction),
    ("setColor", "Light3D.setColor", light_set_color),
    ("setIntensity", "Light3D.setIntensity", light_set_intensity),
    ("setRange", "Light3D.setRange", light_set_range),
    ("setAngles", "Light3D.setAngles", light_set_angles),
    (
        "setCastShadow",
        "Light3D.setCastShadow",
        light_set_cast_shadow,
    ),
    ("setEnabled", "Light3D.setEnabled", light_set_enabled),
    ("destroy", "Light3D.destroy", light_destroy),
];

fn build_light_metatable(vm: &mut Vm) -> Result<Table, ScriptError> {
    make_methods_metatable(vm, LIGHT_METHODS, None)
}

fn model_asset_clips(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let out = ctx.create_table().map_err(HostError::from)?;
    let Some(Value::Table(t)) = args.0.first() else {
        ctx.push(Value::Table(out))?;
        return Ok(1);
    };
    let Ok(aid) = t.get::<_, f64>(ctx, "_asset_id") else {
        ctx.push(Value::Table(out))?;
        return Ok(1);
    };
    let names: Vec<String> = {
        let w = state.world.borrow();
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
    ctx.push(Value::Table(out))?;
    Ok(1)
}

fn model_asset_bones(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let out = ctx.create_table().map_err(HostError::from)?;
    let Some(Value::Table(t)) = args.0.first() else {
        ctx.push(Value::Table(out))?;
        return Ok(1);
    };
    let Ok(aid) = t.get::<_, f64>(ctx, "_asset_id") else {
        ctx.push(Value::Table(out))?;
        return Ok(1);
    };
    let names: Vec<String> = {
        let w = state.world.borrow();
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
    ctx.push(Value::Table(out))?;
    Ok(1)
}

fn model_asset_morph_count(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(Value::Table(t)) = args.0.first() else {
        ctx.push(0.0f64)?;
        return Ok(1);
    };
    let Ok(aid) = t.get::<_, f64>(ctx, "_asset_id") else {
        ctx.push(0.0f64)?;
        return Ok(1);
    };
    let count = {
        let w = state.world.borrow();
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
    ctx.push(count as f64)?;
    Ok(1)
}

fn model_asset_bounds(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(Value::Table(t)) = args.0.first() else {
        let b = make_bounds_table(ctx, [0.0; 3], [0.0; 3]).map_err(HostError::from)?;
        ctx.push(Value::Table(b))?;
        return Ok(1);
    };
    let aid = t.get::<_, f64>(ctx, "_asset_id").ok().map(|v| v as u32);
    let (bmin, bmax) = aid
        .and_then(|id| {
            let w = state.world.borrow();
            let reg = w.registry.borrow();
            reg.models_by_id
                .get(&id)
                .map(|a| (a.model.bounds.min, a.model.bounds.max))
        })
        .unwrap_or(([0.0; 3], [0.0; 3]));
    let b = make_bounds_table(ctx, bmin, bmax).map_err(HostError::from)?;
    ctx.push(Value::Table(b))?;
    Ok(1)
}

const MODEL_ASSET_METHODS: &[(&str, &str, NativeHostFn)] = &[
    ("clips", "ModelAsset3D.clips", model_asset_clips),
    ("bones", "ModelAsset3D.bones", model_asset_bones),
    (
        "morphCount",
        "ModelAsset3D.morphCount",
        model_asset_morph_count,
    ),
    ("bounds", "ModelAsset3D.bounds", model_asset_bounds),
];

fn build_model_asset_metatable(vm: &mut Vm) -> Result<Table, ScriptError> {
    make_methods_metatable(vm, MODEL_ASSET_METHODS, None)
}

fn audio_play(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(Value::Table(t)) = args.0.first() else {
        return Ok(0);
    };
    let Some(path) = t.get::<_, Option<String>>(ctx, "_path").ok().flatten() else {
        return Ok(0);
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
    let mut w = state.world.borrow_mut();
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
    Ok(0)
}

fn audio_stop(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(Value::Table(t)) = args.0.first() else {
        return Ok(0);
    };
    let Some(path) = t.get::<_, Option<String>>(ctx, "_path").ok().flatten() else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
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
    Ok(0)
}

const AUDIO_METHODS: &[(&str, &str, NativeHostFn)] = &[
    ("play", "AudioClip.play", audio_play),
    ("stop", "AudioClip.stop", audio_stop),
];

fn build_audio_metatable(vm: &mut Vm) -> Result<Table, ScriptError> {
    make_methods_metatable(vm, AUDIO_METHODS, None)
}

// =========================================================================
// Camera3D and Scene3D objects
// =========================================================================

fn camera_perspective(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let fov = arg_f32(ctx, 2).unwrap_or(40.0).clamp(1.0, 175.0);
    let near = arg_f32(ctx, 3).unwrap_or(0.05).max(1e-4);
    let far = arg_f32(ctx, 4).unwrap_or(200.0).max(near + 0.01);
    let mut w = state.world.borrow_mut();
    w.camera.projection = CameraProjection::Perspective {
        fov_deg: fov,
        near,
        far,
    };
    w.dirty_render = true;
    Ok(0)
}

fn camera_ortho(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let height = arg_f32(ctx, 2).unwrap_or(10.0).max(1e-3);
    let near = arg_f32(ctx, 3).unwrap_or(0.05).max(1e-4);
    let far = arg_f32(ctx, 4).unwrap_or(200.0).max(near + 0.01);
    let mut w = state.world.borrow_mut();
    w.camera.projection = CameraProjection::Ortho { height, near, far };
    w.dirty_render = true;
    Ok(0)
}

fn camera_set_position(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let pos = if ctx.top() >= 4 {
        match (arg_f32(ctx, 2), arg_f32(ctx, 3), arg_f32(ctx, 4)) {
            (Some(x), Some(y), Some(z)) => Some([x, y, z]),
            _ => None,
        }
    } else {
        extract_vec3_arg(ctx, 2, &state.mts.keys)
    };
    let Some(pos) = pos else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    w.camera.position = pos;
    w.dirty_render = true;
    Ok(0)
}

fn camera_position(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    ctx.push(Value::Vector(state.world.borrow().camera.position))?;
    Ok(1)
}

fn camera_set_rotation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(q) = extract_quat_arg(ctx, 2, &state.mts.keys) else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    w.camera.rotation = q;
    w.dirty_render = true;
    Ok(0)
}

fn camera_rotation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let q = state.world.borrow().camera.rotation;
    push_quat(ctx, q, &state.mts.keys, &state.mts.quat_mt)?;
    Ok(1)
}

fn camera_look_at(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(target) = extract_vec3_arg(ctx, 2, keys) else {
        return Ok(0);
    };
    let up = extract_vec3_arg(ctx, 3, keys).unwrap_or([0.0, 1.0, 0.0]);
    let mut w = state.world.borrow_mut();
    let pos = w.camera.position;
    let fwd = [target[0] - pos[0], target[1] - pos[1], target[2] - pos[2]];
    w.camera.rotation = quat::look_rotation(fwd, up);
    w.dirty_render = true;
    Ok(0)
}

fn camera_screen_to_ray(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let x = arg_f32(ctx, 2).unwrap_or(0.0);
    let y = arg_f32(ctx, 3).unwrap_or(0.0);
    let (origin, dir) = {
        let w = state.world.borrow();
        let vw = w.width.max(1.0);
        let vh = w.height.max(1.0);
        let vp = w.camera.view_proj(vw / vh);
        spatial::invert_mat4(&vp)
            .and_then(|inv_vp| spatial::screen_to_ray(x, y, vw, vh, &inv_vp))
            .unwrap_or((w.camera.position, [0.0, 0.0, -1.0]))
    };
    let keys = &state.mts.keys;
    ctx.push_table_fields(
        &[
            (&keys.origin, Value::Vector(origin)),
            (&keys.dir, Value::Vector(dir)),
        ],
        None,
    )?;
    Ok(1)
}

fn camera_world_to_screen(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let pos = extract_vec3_arg(ctx, 2, keys).unwrap_or([0.0; 3]);
    let (sx, sy, depth, visible) = {
        let w = state.world.borrow();
        let vw = w.width.max(1.0);
        let vh = w.height.max(1.0);
        let vp = w.camera.view_proj(vw / vh);
        let ([px, py], d, vis) = spatial::world_to_screen(pos, vw, vh, &vp);
        (px, py, d, vis)
    };
    ctx.push_table_fields(
        &[
            (&keys.x, Value::Number(f64::from(sx))),
            (&keys.y, Value::Number(f64::from(sy))),
            (&keys.depth, Value::Number(f64::from(depth))),
            (&keys.visible, Value::Boolean(visible)),
        ],
        None,
    )?;
    Ok(1)
}

const CAMERA_METHODS: &[(&str, &str, NativeHostFn)] = &[
    ("perspective", "Camera3D.perspective", camera_perspective),
    ("ortho", "Camera3D.ortho", camera_ortho),
    ("setPosition", "Camera3D.setPosition", camera_set_position),
    ("position", "Camera3D.position", camera_position),
    ("setRotation", "Camera3D.setRotation", camera_set_rotation),
    ("rotation", "Camera3D.rotation", camera_rotation),
    ("lookAt", "Camera3D.lookAt", camera_look_at),
    ("screenToRay", "Camera3D.screenToRay", camera_screen_to_ray),
    (
        "worldToScreen",
        "Camera3D.worldToScreen",
        camera_world_to_screen,
    ),
];

fn build_camera_table(vm: &mut Vm) -> Result<Table, ScriptError> {
    let cam = vm.create_table().map_err(vm_init_err)?;
    let mt = make_methods_metatable(vm, CAMERA_METHODS, None)?;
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

fn scene_model(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(path) = val_string(ctx, args.0.get(1)) else {
        return Err(host_err("scene:model expected asset path string"));
    };
    let asset_ref = crate::script::ScriptAssetRef::Name(path.clone());
    let aid = {
        let w = state.world.borrow();
        let reg = w.registry.borrow();
        reg.resolve_model(&asset_ref)
    };
    let Some(asset_id) = aid else {
        state.world.borrow_mut().record_missing_model(&asset_ref);
        return Err(host_err(format!("unknown Model3d asset '{path}'")));
    };
    let t = make_model_asset_table(ctx, asset_id, &path, &state.mts.model_asset_mt)
        .map_err(HostError::from)?;
    ctx.push(Value::Table(t))?;
    Ok(1)
}

fn scene_material(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(path) = val_string(ctx, args.0.get(1)) else {
        return Err(host_err("scene:material expected shader path string"));
    };
    let asset_ref = crate::script::ScriptAssetRef::Name(path);
    let h = state
        .world
        .borrow_mut()
        .create_material(&asset_ref)
        .map_err(host_err)?;
    let t = make_material_handle_table(ctx, h, &state.mts.material_mt).map_err(HostError::from)?;
    ctx.push(Value::Table(t))?;
    Ok(1)
}

fn scene_image(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(path) = val_string(ctx, args.0.get(1)) else {
        return Err(host_err("scene:image expected asset path string"));
    };
    let t = make_image_asset_table(ctx, "image", None, &path, None, &state.mts.image_asset_mt)
        .map_err(HostError::from)?;
    ctx.push(Value::Table(t))?;
    Ok(1)
}

fn scene_audio(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(path) = val_string(ctx, args.0.get(1)) else {
        return Err(host_err("scene:audio expected asset path string"));
    };
    let t = make_audio_clip_table(ctx, &path, &state.mts.audio_mt).map_err(HostError::from)?;
    ctx.push(Value::Table(t))?;
    Ok(1)
}

fn scene_spawn(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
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
    let h = state
        .world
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
        let rs_opt = opts
            .get::<_, Value>(ctx, "receiveShadow")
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
            let mut w = state.world.borrow_mut();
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
            let mut w = state.world.borrow_mut();
            if let Err(err) = w.set_entity_parent(h, Some(parent)) {
                w.destroy_entity(h);
                return Err(host_err(err));
            }
        }
    }

    let t = make_entity_handle_table(ctx, h, &state.mts.entity_mt).map_err(HostError::from)?;
    ctx.push(Value::Table(t))?;
    Ok(1)
}

fn scene_spawn_batch(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let source = read_geometry_source(ctx, args.0.get(1), false);
    if matches!(source, EntityGeometrySource::Empty) {
        return Err(host_err("scene:spawnBatch expected ModelAsset3D or Mesh3D"));
    }
    let max_count =
        val_f64(args.0.get(2)).ok_or_else(|| host_err("scene:spawnBatch expected maxCount"))?;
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
        let mut w = state.world.borrow_mut();
        let h = w
            .spawn_batch(source, max_count as usize, mat)
            .map_err(host_err)?;
        w.batches[h.slot as usize].cast_shadow = cast_shadow;
        w.batches[h.slot as usize].visible = visible;
        h
    };
    let t = make_batch_handle_table(ctx, h, &state.mts.batch_mt).map_err(HostError::from)?;
    ctx.push(Value::Table(t))?;
    Ok(1)
}

fn scene_add_light(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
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
    let h = state
        .world
        .borrow_mut()
        .add_light(entry)
        .map_err(host_err)?;
    let t = make_light_handle_table(ctx, h, &state.mts.light_mt).map_err(HostError::from)?;
    ctx.push(Value::Table(t))?;
    Ok(1)
}

fn scene_set_environment(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let preset = match val_string(ctx, args.0.get(1)).as_deref() {
        Some("warm") => Model3dEnvironmentPreset::Warm,
        Some("cool") => Model3dEnvironmentPreset::Cool,
        Some("dark") => Model3dEnvironmentPreset::Dark,
        Some("sunset") => Model3dEnvironmentPreset::Sunset,
        Some("neon") => Model3dEnvironmentPreset::Neon,
        _ => Model3dEnvironmentPreset::Studio,
    };
    let mut w = state.world.borrow_mut();
    w.environment = preset;
    w.dirty_render = true;
    Ok(0)
}

fn scene_set_exposure(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    if let Some(v) = val_f32(args.0.get(1)) {
        let mut w = state.world.borrow_mut();
        w.exposure = v.clamp(0.05, 8.0);
        w.dirty_render = true;
    }
    Ok(0)
}

fn scene_set_tone_mapping(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let mode = match val_string(ctx, args.0.get(1)).as_deref() {
        Some("aces") => Model3dToneMapping::Aces,
        Some("linear") => Model3dToneMapping::Linear,
        _ => Model3dToneMapping::AgX,
    };
    let mut w = state.world.borrow_mut();
    w.tone_mapping = mode;
    w.dirty_render = true;
    Ok(0)
}

fn scene_set_background(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let bg = match args.0.get(1) {
        None | Some(Value::Nil) => None,
        Some(v) => extract_color_rgba(ctx, v),
    };
    let mut w = state.world.borrow_mut();
    w.background = bg;
    w.dirty_render = true;
    Ok(0)
}

fn scene_set_shadows(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let mode = match val_string(ctx, args.0.get(1)).as_deref() {
        Some("contact") => Scene3dShadowMode::Contact,
        Some("directional") => Scene3dShadowMode::Directional,
        _ => Scene3dShadowMode::None,
    };
    let mut w = state.world.borrow_mut();
    w.shadow_mode = mode;
    w.dirty_render = true;
    Ok(0)
}

fn scene_emit(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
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
    state
        .world
        .borrow_mut()
        .emit_event(name, payload)
        .map_err(host_err)?;
    Ok(0)
}

fn scene_raycast(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let hit = (|| {
        let origin = args.0.get(1).and_then(|v| extract_vec3(ctx, v))?;
        let dir = args.0.get(2).and_then(|v| extract_vec3(ctx, v))?;
        let max_dist = parse_opt_non_neg_f32(args.0.get(3), 1_000.0)?;
        let mask = parse_opt_mask(args.0.get(4))?;
        state
            .world
            .borrow_mut()
            .raycast_all(origin, dir, max_dist, mask)
            .into_iter()
            .next()
    })();
    let t = ctx.create_table().map_err(HostError::from)?;
    if let Some(h) = hit {
        let ent = make_entity_handle_table(ctx, h.entity, &state.mts.entity_mt)
            .map_err(HostError::from)?;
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
    ctx.push(Value::Table(t))?;
    Ok(1)
}

fn scene_raycast_all(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let out = ctx.create_table().map_err(HostError::from)?;
    let Some(origin) = args.0.get(1).and_then(|v| extract_vec3(ctx, v)) else {
        ctx.push(Value::Table(out))?;
        return Ok(1);
    };
    let Some(dir) = args.0.get(2).and_then(|v| extract_vec3(ctx, v)) else {
        ctx.push(Value::Table(out))?;
        return Ok(1);
    };
    let Some(max_dist) = parse_opt_non_neg_f32(args.0.get(3), 1_000.0) else {
        ctx.push(Value::Table(out))?;
        return Ok(1);
    };
    let Some(mask) = parse_opt_mask(args.0.get(4)) else {
        ctx.push(Value::Table(out))?;
        return Ok(1);
    };
    let hits = state
        .world
        .borrow_mut()
        .raycast_all(origin, dir, max_dist, mask);
    for (i, h) in hits.into_iter().enumerate() {
        let row = ctx.create_table().map_err(HostError::from)?;
        let ent = make_entity_handle_table(ctx, h.entity, &state.mts.entity_mt)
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
    ctx.push(Value::Table(out))?;
    Ok(1)
}

fn scene_overlap_sphere(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let out = ctx.create_table().map_err(HostError::from)?;
    let Some(center) = args.0.get(1).and_then(|v| extract_vec3(ctx, v)) else {
        ctx.push(Value::Table(out))?;
        return Ok(1);
    };
    let Some(radius) = val_f32(args.0.get(2)).filter(|&r| r >= 0.0) else {
        ctx.push(Value::Table(out))?;
        return Ok(1);
    };
    let Some(mask) = parse_opt_mask(args.0.get(3)) else {
        ctx.push(Value::Table(out))?;
        return Ok(1);
    };
    let ents = state
        .world
        .borrow_mut()
        .overlap_sphere(center, radius, mask);
    for (i, eh) in ents.into_iter().enumerate() {
        let t = make_entity_handle_table(ctx, eh, &state.mts.entity_mt).map_err(HostError::from)?;
        out.set(ctx, (i + 1) as i64, t).map_err(HostError::from)?;
    }
    ctx.push(Value::Table(out))?;
    Ok(1)
}

fn scene_overlap_aabb(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let out = ctx.create_table().map_err(HostError::from)?;
    let Some(min_v) = args.0.get(1).and_then(|v| extract_vec3(ctx, v)) else {
        ctx.push(Value::Table(out))?;
        return Ok(1);
    };
    let Some(max_v) = args.0.get(2).and_then(|v| extract_vec3(ctx, v)) else {
        ctx.push(Value::Table(out))?;
        return Ok(1);
    };
    let Some(mask) = parse_opt_mask(args.0.get(3)) else {
        ctx.push(Value::Table(out))?;
        return Ok(1);
    };
    let ents = state.world.borrow_mut().overlap_aabb(min_v, max_v, mask);
    for (i, eh) in ents.into_iter().enumerate() {
        let t = make_entity_handle_table(ctx, eh, &state.mts.entity_mt).map_err(HostError::from)?;
        out.set(ctx, (i + 1) as i64, t).map_err(HostError::from)?;
    }
    ctx.push(Value::Table(out))?;
    Ok(1)
}

fn scene_haptic(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let first_arg: isize = if is_scene3d_receiver(ctx, 1) { 2 } else { 1 };
    // Parse Luau arguments before borrowing `world` so any `__index`
    // metamethod re-entering `scene:*` cannot trip a RefCell borrow panic.
    if let Some(req) = crate::haptic::parse_luau_haptic_args(ctx, first_arg)? {
        state.world.borrow_mut().queue_haptic(req);
    }
    Ok(0)
}

fn scene_stop_haptics(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    state
        .world
        .borrow_mut()
        .queue_haptic(crate::haptic::ScriptHapticRequest::Stop);
    Ok(0)
}

fn scene_index(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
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
    let state = host_state(ctx)?;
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
        SceneField::Width => ctx.push(f64::from(state.world.borrow().width))?,
        SceneField::Height => ctx.push(f64::from(state.world.borrow().height))?,
        SceneField::PixelRatio => ctx.push(f64::from(state.world.borrow().pixel_ratio))?,
        SceneField::ReducedMotion => ctx.push(state.world.borrow().reduced_motion)?,
        SceneField::Time => ctx.push(f64::from(state.world.borrow().elapsed_time))?,
        SceneField::Dt => ctx.push(f64::from(state.world.borrow().last_dt))?,
        SceneField::Camera => {
            let cam = state.camera_table.borrow().clone();
            match cam {
                Some(cam) => ctx.push(cam)?,
                None => ctx.push(Value::Nil)?,
            }
        }
        SceneField::Other => {
            let methods = state.scene_methods.borrow().clone();
            if let Some(methods) = methods {
                let key = ctx.value(2)?;
                let val: Value = methods.raw_get(ctx, key).map_err(HostError::from)?;
                ctx.push(val)?;
            } else {
                ctx.push(Value::Nil)?;
            }
        }
    }
    Ok(1)
}

const SCENE_METHODS: &[(&str, &str, NativeHostFn)] = &[
    ("model", "Scene3D.model", scene_model),
    ("material", "Scene3D.material", scene_material),
    ("image", "Scene3D.image", scene_image),
    ("audio", "Scene3D.audio", scene_audio),
    ("spawn", "Scene3D.spawn", scene_spawn),
    ("spawnBatch", "Scene3D.spawnBatch", scene_spawn_batch),
    ("addLight", "Scene3D.addLight", scene_add_light),
    (
        "setEnvironment",
        "Scene3D.setEnvironment",
        scene_set_environment,
    ),
    ("setExposure", "Scene3D.setExposure", scene_set_exposure),
    (
        "setToneMapping",
        "Scene3D.setToneMapping",
        scene_set_tone_mapping,
    ),
    (
        "setBackground",
        "Scene3D.setBackground",
        scene_set_background,
    ),
    ("setShadows", "Scene3D.setShadows", scene_set_shadows),
    ("emit", "Scene3D.emit", scene_emit),
    ("haptic", "Scene3D.haptic", scene_haptic),
    ("stopHaptics", "Scene3D.stopHaptics", scene_stop_haptics),
    ("raycast", "Scene3D.raycast", scene_raycast),
    ("raycastAll", "Scene3D.raycastAll", scene_raycast_all),
    (
        "overlapSphere",
        "Scene3D.overlapSphere",
        scene_overlap_sphere,
    ),
    ("overlapAabb", "Scene3D.overlapAabb", scene_overlap_aabb),
];

fn build_scene_table(vm: &mut Vm, camera_table: &Table) -> Result<Table, ScriptError> {
    let scene = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;
    vm.register_named_fns(&methods, SCENE_METHODS)
        .map_err(vm_init_err)?;

    if let Some(state) = vm.app_data::<Scene3dHostState>() {
        *state.camera_table.borrow_mut() = Some(camera_table.clone());
        *state.scene_methods.borrow_mut() = Some(methods);
    }

    let mt = vm.create_table().map_err(vm_init_err)?;
    let receiver_marker = vm
        .create_userdata(Scene3dReceiverMarker)
        .map_err(vm_init_err)?;
    mt.set(vm, "__nux_scene3d", receiver_marker)
        .map_err(vm_init_err)?;
    let index_fn = vm
        .create_fn("Scene3D.__index", scene_index)
        .map_err(vm_init_err)?;
    mt.set(vm, "__index", index_fn).map_err(vm_init_err)?;
    scene.set_metatable(vm, Some(&mt)).map_err(vm_init_err)?;
    Ok(scene)
}

// =========================================================================
// Global Constructors (`late`, `Vector`, `Color`, `Quat`, `Mat4`, `Mesh3D`)
// =========================================================================

fn global_late(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    ctx.push(Value::Nil)?;
    Ok(1)
}

fn global_vector_xy(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let x: f64 = ctx.get(1)?;
    let y: f64 = ctx.get(2)?;
    let t = ctx.create_table().map_err(HostError::from)?;
    t.set(ctx, "x", x).map_err(HostError::from)?;
    t.set(ctx, "y", y).map_err(HostError::from)?;
    ctx.push(t)?;
    Ok(1)
}

fn global_color_rgb(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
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
}

fn global_color_rgba(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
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
}

fn global_color_hex(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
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
}

fn global_quat_identity(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    push_quat(ctx, quat::IDENTITY, &state.mts.keys, &state.mts.quat_mt)?;
    Ok(1)
}

fn global_quat_from_euler(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let [rx, ry, rz] = if ctx.top() >= 3 {
        [
            arg_f32(ctx, 1).unwrap_or(0.0),
            arg_f32(ctx, 2).unwrap_or(0.0),
            arg_f32(ctx, 3).unwrap_or(0.0),
        ]
    } else {
        extract_vec3_arg(ctx, 1, keys).unwrap_or([0.0; 3])
    };
    push_quat(
        ctx,
        quat::from_euler_yxz(rx, ry, rz),
        keys,
        &state.mts.quat_mt,
    )?;
    Ok(1)
}

fn global_quat_from_axis_angle(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let axis = extract_vec3_arg(ctx, 1, keys).unwrap_or([0.0, 1.0, 0.0]);
    let angle = arg_f32(ctx, 2).unwrap_or(0.0);
    push_quat(
        ctx,
        quat::from_axis_angle(axis, angle),
        keys,
        &state.mts.quat_mt,
    )?;
    Ok(1)
}

fn global_quat_look_rotation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let fwd = extract_vec3_arg(ctx, 1, keys).unwrap_or([0.0, 0.0, -1.0]);
    let up = extract_vec3_arg(ctx, 2, keys).unwrap_or([0.0, 1.0, 0.0]);
    push_quat(ctx, quat::look_rotation(fwd, up), keys, &state.mts.quat_mt)?;
    Ok(1)
}

fn global_quat_slerp(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let a = extract_quat_arg(ctx, 1, keys).unwrap_or(quat::IDENTITY);
    let b = extract_quat_arg(ctx, 2, keys).unwrap_or(quat::IDENTITY);
    let t_val = arg_f32(ctx, 3).unwrap_or(0.0);
    push_quat(ctx, quat::slerp(a, b, t_val), keys, &state.mts.quat_mt)?;
    Ok(1)
}

fn global_mat4_identity(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    push_mat4(ctx, model_math::IDENTITY, &state.mts.mat4_mt)?;
    Ok(1)
}

fn global_mat4_trs(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let pos = extract_vec3_arg(ctx, 1, keys).unwrap_or([0.0; 3]);
    let rot = extract_quat_arg(ctx, 2, keys).unwrap_or(quat::IDENTITY);
    let scale = extract_scale_arg(ctx, 3, keys).unwrap_or([1.0; 3]);
    push_mat4(ctx, model_math::trs(pos, rot, scale), &state.mts.mat4_mt)?;
    Ok(1)
}

fn global_mat4_from_translation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let p = extract_vec3_arg(ctx, 1, &state.mts.keys).unwrap_or([0.0; 3]);
    push_mat4(
        ctx,
        model_math::trs(p, quat::IDENTITY, [1.0; 3]),
        &state.mts.mat4_mt,
    )?;
    Ok(1)
}

fn global_mat4_from_scale(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let s = extract_scale_arg(ctx, 1, &state.mts.keys).unwrap_or([1.0; 3]);
    push_mat4(
        ctx,
        model_math::trs([0.0; 3], quat::IDENTITY, s),
        &state.mts.mat4_mt,
    )?;
    Ok(1)
}

fn global_mat4_from_rotation_x(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let a = arg_f32(ctx, 1).unwrap_or(0.0);
    let q = quat::from_axis_angle([1.0, 0.0, 0.0], a);
    push_mat4(ctx, quat::to_matrix(q), &state.mts.mat4_mt)?;
    Ok(1)
}

fn global_mat4_from_rotation_y(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let a = arg_f32(ctx, 1).unwrap_or(0.0);
    let q = quat::from_axis_angle([0.0, 1.0, 0.0], a);
    push_mat4(ctx, quat::to_matrix(q), &state.mts.mat4_mt)?;
    Ok(1)
}

fn global_mat4_from_rotation_z(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let a = arg_f32(ctx, 1).unwrap_or(0.0);
    let q = quat::from_axis_angle([0.0, 0.0, 1.0], a);
    push_mat4(ctx, quat::to_matrix(q), &state.mts.mat4_mt)?;
    Ok(1)
}

fn global_mat4_look_at(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let eye = extract_vec3_arg(ctx, 1, keys).unwrap_or([0.0, 0.0, 4.0]);
    let target = extract_vec3_arg(ctx, 2, keys).unwrap_or([0.0; 3]);
    let up = extract_vec3_arg(ctx, 3, keys).unwrap_or([0.0, 1.0, 0.0]);
    push_mat4(
        ctx,
        spatial::look_at_matrix(eye, target, up),
        &state.mts.mat4_mt,
    )?;
    Ok(1)
}

fn global_mat4_perspective(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let fov = arg_f32(ctx, 1).unwrap_or(40.0).clamp(1.0, 175.0);
    let aspect = arg_f32(ctx, 2).unwrap_or(1.0).max(1e-4);
    let near = arg_f32(ctx, 3).unwrap_or(0.05).max(1e-4);
    let far = arg_f32(ctx, 4).unwrap_or(200.0).max(near + 0.01);
    push_mat4(
        ctx,
        spatial::perspective_matrix(fov.to_radians(), aspect, near, far),
        &state.mts.mat4_mt,
    )?;
    Ok(1)
}

fn global_mat4_ortho(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let hw = arg_f32(ctx, 1).unwrap_or(5.0).max(1e-3);
    let hh = arg_f32(ctx, 2).unwrap_or(5.0).max(1e-3);
    let near = arg_f32(ctx, 3).unwrap_or(0.05).max(1e-4);
    let far = arg_f32(ctx, 4).unwrap_or(200.0).max(near + 0.01);
    push_mat4(
        ctx,
        spatial::ortho_matrix(hw, hh, near, far),
        &state.mts.mat4_mt,
    )?;
    Ok(1)
}

fn global_mesh_box(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let w = val_f32(args.0.first()).unwrap_or(1.0);
    let h = val_f32(args.0.get(1)).unwrap_or(w);
    let d = val_f32(args.0.get(2)).unwrap_or(w);
    let (mesh, bounds) = primitive::build_box(w, h, d);
    let handle = state
        .world
        .borrow_mut()
        .alloc_procedural_mesh(mesh, bounds, false)
        .map_err(host_err)?;
    let t = make_mesh_handle_table(ctx, handle, &state.mts.mesh_mt).map_err(HostError::from)?;
    ctx.push(Value::Table(t))?;
    Ok(1)
}

fn global_mesh_sphere(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let radius = val_f32(args.0.first()).unwrap_or(0.5);
    let segs = val_f64(args.0.get(1)).unwrap_or(24.0).clamp(3.0, 128.0) as u32;
    let rings = val_f64(args.0.get(2)).unwrap_or(16.0).clamp(2.0, 64.0) as u32;
    let (mesh, bounds) = primitive::build_sphere(radius, segs, rings);
    let handle = state
        .world
        .borrow_mut()
        .alloc_procedural_mesh(mesh, bounds, false)
        .map_err(host_err)?;
    let t = make_mesh_handle_table(ctx, handle, &state.mts.mesh_mt).map_err(HostError::from)?;
    ctx.push(Value::Table(t))?;
    Ok(1)
}

fn global_mesh_plane(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let w = val_f32(args.0.first()).unwrap_or(1.0);
    let d = val_f32(args.0.get(1)).unwrap_or(w);
    let sx = val_f64(args.0.get(2)).unwrap_or(1.0).clamp(1.0, 255.0) as u32;
    let sz = val_f64(args.0.get(3)).unwrap_or(1.0).clamp(1.0, 255.0) as u32;
    let (mesh, bounds) = primitive::build_plane(w, d, sx, sz);
    let handle = state
        .world
        .borrow_mut()
        .alloc_procedural_mesh(mesh, bounds, false)
        .map_err(host_err)?;
    let t = make_mesh_handle_table(ctx, handle, &state.mts.mesh_mt).map_err(HostError::from)?;
    ctx.push(Value::Table(t))?;
    Ok(1)
}

fn global_mesh_cylinder(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let rt = val_f32(args.0.first()).unwrap_or(0.5);
    let rb = val_f32(args.0.get(1)).unwrap_or(rt);
    let h = val_f32(args.0.get(2)).unwrap_or(1.0);
    let segs = val_f64(args.0.get(3)).unwrap_or(24.0).clamp(3.0, 128.0) as u32;
    let (mesh, bounds) = primitive::build_cylinder(rt, rb, h, segs);
    let handle = state
        .world
        .borrow_mut()
        .alloc_procedural_mesh(mesh, bounds, false)
        .map_err(host_err)?;
    let t = make_mesh_handle_table(ctx, handle, &state.mts.mesh_mt).map_err(HostError::from)?;
    ctx.push(Value::Table(t))?;
    Ok(1)
}

fn global_mesh_capsule(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let r = val_f32(args.0.first()).unwrap_or(0.25);
    let h = val_f32(args.0.get(1)).unwrap_or(1.0);
    let segs = val_f64(args.0.get(2)).unwrap_or(24.0).clamp(3.0, 128.0) as u32;
    let (mesh, bounds) = primitive::build_capsule(r, h, segs);
    let handle = state
        .world
        .borrow_mut()
        .alloc_procedural_mesh(mesh, bounds, false)
        .map_err(host_err)?;
    let t = make_mesh_handle_table(ctx, handle, &state.mts.mesh_mt).map_err(HostError::from)?;
    ctx.push(Value::Table(t))?;
    Ok(1)
}

fn global_mesh_from_data(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let args: MultiValue = ctx.args()?;
    let Some(Value::Table(desc)) = args.0.first() else {
        return Err(host_err("Mesh3D.fromData expected descriptor table"));
    };
    let pos_val: Value = desc.get(ctx, "positions").map_err(HostError::from)?;
    let positions = extract_vec3_list(ctx, &pos_val, MAX_PROCEDURAL_VERTICES)?;
    let idx_fmt = match desc.get::<_, Value>(ctx, "indexFormat") {
        Ok(v) if !v.is_nil() => {
            let fmt = val_string(ctx, Some(&v))
                .ok_or_else(|| host_err("Mesh3D.fromData indexFormat must be 'u16' or 'u32'"))?;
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
    let handle = state
        .world
        .borrow_mut()
        .alloc_procedural_mesh(mesh, bounds, dynamic)
        .map_err(host_err)?;
    let t = make_mesh_handle_table(ctx, handle, &state.mts.mesh_mt).map_err(HostError::from)?;
    ctx.push(Value::Table(t))?;
    Ok(1)
}

#[inline(never)]
fn install_global_table(
    vm: &mut Vm,
    globals: &Table,
    global_name: &str,
    entries: &[(&str, &str, NativeHostFn)],
) -> Result<(), ScriptError> {
    let tbl = vm.create_table().map_err(vm_init_err)?;
    vm.register_named_fns(&tbl, entries).map_err(vm_init_err)?;
    globals.set(vm, global_name, tbl).map_err(vm_init_err)?;
    Ok(())
}

const GLOBAL_TABLES: &[(&str, &[(&str, &str, NativeHostFn)])] = &[
    ("Vector", &[("xy", "Vector.xy", global_vector_xy)]),
    (
        "Color",
        &[
            ("rgb", "Color.rgb", global_color_rgb),
            ("rgba", "Color.rgba", global_color_rgba),
            ("hex", "Color.hex", global_color_hex),
        ],
    ),
    (
        "Quat",
        &[
            ("identity", "Quat.identity", global_quat_identity),
            ("fromEuler", "Quat.fromEuler", global_quat_from_euler),
            (
                "fromAxisAngle",
                "Quat.fromAxisAngle",
                global_quat_from_axis_angle,
            ),
            (
                "lookRotation",
                "Quat.lookRotation",
                global_quat_look_rotation,
            ),
            ("slerp", "Quat.slerp", global_quat_slerp),
        ],
    ),
    (
        "Mat4",
        &[
            ("identity", "Mat4.identity", global_mat4_identity),
            ("trs", "Mat4.trs", global_mat4_trs),
            (
                "fromTranslation",
                "Mat4.fromTranslation",
                global_mat4_from_translation,
            ),
            ("fromScale", "Mat4.fromScale", global_mat4_from_scale),
            (
                "fromRotationX",
                "Mat4.fromRotationX",
                global_mat4_from_rotation_x,
            ),
            (
                "fromRotationY",
                "Mat4.fromRotationY",
                global_mat4_from_rotation_y,
            ),
            (
                "fromRotationZ",
                "Mat4.fromRotationZ",
                global_mat4_from_rotation_z,
            ),
            ("lookAt", "Mat4.lookAt", global_mat4_look_at),
            ("perspective", "Mat4.perspective", global_mat4_perspective),
            ("ortho", "Mat4.ortho", global_mat4_ortho),
        ],
    ),
    (
        "Mesh3D",
        &[
            ("box", "Mesh3D.box", global_mesh_box),
            ("sphere", "Mesh3D.sphere", global_mesh_sphere),
            ("plane", "Mesh3D.plane", global_mesh_plane),
            ("cylinder", "Mesh3D.cylinder", global_mesh_cylinder),
            ("capsule", "Mesh3D.capsule", global_mesh_capsule),
            ("fromData", "Mesh3D.fromData", global_mesh_from_data),
        ],
    ),
];

fn install_globals(vm: &mut Vm) -> Result<(), ScriptError> {
    let globals = vm.globals().map_err(vm_init_err)?;

    let late_fn = vm.create_fn("late", global_late).map_err(vm_init_err)?;
    globals.set(vm, "late", late_fn).map_err(vm_init_err)?;

    for &(name, entries) in GLOBAL_TABLES {
        install_global_table(vm, &globals, name, entries)?;
    }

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
