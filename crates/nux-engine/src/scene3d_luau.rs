//! Safe pure-Rust `nuxie-luau-vm` bindings for `<scene3d>`.
//!
//! Exposes the full Spec §3 API (`Quat`, `Mat4`, `Color`, `Mesh3D`, `Entity3D`,
//! `InstanceBatch3D`, `Material3D`, `Camera3D`, `Light3D`, `AudioClip`,
//! `ModelAsset3D`, `Scene3D`, `PointerEvent`, `WheelEvent`) over the flat DOD
//! [`Scene3dWorld`] arena using shared frozen metatables (zero per-entity
//! closure allocation, zero `unsafe`, strict `is_finite` validation).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use nux_luau_vm::{Function, HostCtx, HostError, LuaString, NativeHostFn, Table, Value, Vm};
use nux_model3d::math::{self as model_math, Matrix};
use nux_model3d::primitive::{self, MAX_PROCEDURAL_INDICES, MAX_PROCEDURAL_VERTICES};
use nux_model3d::quat::{self, Quat};
use nux_model3d::spatial;
use nux_render_api::compact_hash_map::CompactStringHashMap as SharedStringMap;
use nux_render_api::{ColorInt, SCENE3D_INSTANCE_STRIDE, ShaderUniformValue};

use super::{
    Batch3dHandle, BoneQuery, CameraProjection, ClipSelector, ColliderKind, CrossfadeClipOptions,
    CrossfadeEasing, CrossfadeFrom, Entity3dHandle, EntityAnimState, EntityGeometrySource,
    Light3dEntry, Light3dHandle, Light3dKind, Material3dHandle, Mesh3dHandle, MorphClearTarget,
    OwnedClipSelector, Scene3dAudioCommand, Scene3dShadowMode, Scene3dWorld, ScriptEventPayload,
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
struct Scene3dKeys([LuaString; 22]);

#[inline(never)]
fn intern_key(vm: &mut Vm, bytes: &[u8]) -> Result<LuaString, ScriptError> {
    vm.create_string(bytes).map_err(vm_init_err)
}

impl Scene3dKeys {
    #[inline(never)]
    fn new(vm: &mut Vm) -> Result<Self, ScriptError> {
        const NAMES: [&[u8]; 22] = [
            b"_kind",
            b"_slot",
            b"_gen",
            b"entity",
            b"mesh",
            b"batch",
            b"material",
            b"x",
            b"y",
            b"z",
            b"w",
            b"r",
            b"g",
            b"b",
            b"a",
            b"origin",
            b"dir",
            b"depth",
            b"visible",
            b"min",
            b"max",
            b"light",
        ];
        let mut keys = Vec::with_capacity(NAMES.len());
        for &name in &NAMES {
            keys.push(intern_key(vm, name)?);
        }
        keys.try_into()
            .map(Self)
            .map_err(|_| ScriptError::VmInit("scene3d key table mismatch".to_owned()))
    }

    #[inline]
    fn kind(&self) -> &LuaString {
        &self.0[0]
    }
    #[inline]
    fn slot(&self) -> &LuaString {
        &self.0[1]
    }
    #[inline]
    fn gen_key(&self) -> &LuaString {
        &self.0[2]
    }
    #[inline]
    fn entity(&self) -> &LuaString {
        &self.0[3]
    }
    #[inline]
    fn mesh(&self) -> &LuaString {
        &self.0[4]
    }
    #[inline]
    fn batch(&self) -> &LuaString {
        &self.0[5]
    }
    #[inline]
    fn material(&self) -> &LuaString {
        &self.0[6]
    }
    #[inline]
    fn x(&self) -> &LuaString {
        &self.0[7]
    }
    #[inline]
    fn y(&self) -> &LuaString {
        &self.0[8]
    }
    #[inline]
    fn z(&self) -> &LuaString {
        &self.0[9]
    }
    #[inline]
    fn w(&self) -> &LuaString {
        &self.0[10]
    }
    #[inline]
    fn r(&self) -> &LuaString {
        &self.0[11]
    }
    #[inline]
    fn g(&self) -> &LuaString {
        &self.0[12]
    }
    #[inline]
    fn b(&self) -> &LuaString {
        &self.0[13]
    }
    #[inline]
    fn a(&self) -> &LuaString {
        &self.0[14]
    }
    #[inline]
    fn origin(&self) -> &LuaString {
        &self.0[15]
    }
    #[inline]
    fn dir(&self) -> &LuaString {
        &self.0[16]
    }
    #[inline]
    fn depth(&self) -> &LuaString {
        &self.0[17]
    }
    #[inline]
    fn visible(&self) -> &LuaString {
        &self.0[18]
    }
    #[inline]
    fn min_key(&self) -> &LuaString {
        &self.0[19]
    }
    #[inline]
    fn max_key(&self) -> &LuaString {
        &self.0[20]
    }
    #[inline]
    fn light(&self) -> &LuaString {
        &self.0[21]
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

/// Dedicated userdata tag for Scene3D `Quat` values (`1..32`, well below
/// `nux-scripting`'s `FIRST_RESERVED_HOST_USERDATA_TAG = 32` and
/// `FIRST_BUILTIN_USERDATA_TAG = 64` so audio/host extensions installed on the
/// same Scene3D VM never collide).
const QUAT_USERDATA_TAG: u8 = 1;

/// Compact 16-byte `[x, y, z, w]` quaternion payload stored in a tagged Luau
/// userdata instead of a 4-field Luau hash table (56 B vs 224 B VM heap
/// charge, zero hash-node allocation, direct-field `.x/.y/.z/.w` reads).
#[derive(Clone, Copy)]
struct Scene3dQuat(Quat);

/// Retained handle metatables installed once per `<scene3d>` VM.
#[derive(Clone)]
struct Scene3dMetatables {
    keys: Rc<Scene3dKeys>,
    quat_methods: Table,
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

/// RAII wrapper ensuring `<scene3d>` Luau audio processors stop immediately
/// on early initialization errors, controller failure, unmount, or drop.
struct Scene3dAudioScopeGuard(Option<Box<dyn crate::audio::Scene3dAudioScope>>);

impl Scene3dAudioScopeGuard {
    fn poll(&mut self) {
        if let Some(scope) = self.0.as_mut() {
            scope.poll();
        }
    }

    fn dispose(&mut self) {
        if let Some(mut scope) = self.0.take() {
            scope.dispose();
        }
    }
}

impl Drop for Scene3dAudioScopeGuard {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Live Luau VM state owned by one `<scene3d>` entry.
///
/// `audio_scope` is declared BEFORE `vm` so Rust's top-to-bottom field drop
/// order stops and detaches all audio processors before tearing down the VM.
pub(super) struct Scene3dVmState {
    audio_scope: Scene3dAudioScopeGuard,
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
        inputs: &SharedStringMap<ScriptInputValue>,
        slot_videos: &SharedStringMap<VideoId>,
        world: Rc<RefCell<Scene3dWorld>>,
        step_budget: Rc<Cell<u64>>,
        deterministic_seed: Option<u64>,
        audio_installer: Option<&Rc<dyn crate::audio::ExternalAudioProcessorInstaller>>,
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
        let audio_scope = match audio_installer {
            Some(installer) => Scene3dAudioScopeGuard(Some(installer.install_on_scene3d_vm(&mut vm)?)),
            None => Scene3dAudioScopeGuard(None),
        };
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
            let _ = tbl_set_val(&mut vm, &self_table, "scene", Value::Table(scene_table));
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
            audio_scope,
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

    pub(super) fn poll_audio(&mut self) {
        self.audio_scope.poll();
    }

    pub(super) fn dispose_audio(&mut self) {
        self.audio_scope.dispose();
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
        slot_videos: &SharedStringMap<VideoId>,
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

trait HostErrMsg {
    fn into_host_err(self) -> HostError;
}

#[cold]
#[inline(never)]
fn host_err_str(msg: &str) -> HostError {
    HostError::from(nux_luau_vm::Error::Host(msg.to_owned()))
}

#[cold]
#[inline(never)]
fn host_err_string(msg: String) -> HostError {
    HostError::from(nux_luau_vm::Error::Host(msg))
}

impl HostErrMsg for &str {
    #[inline]
    fn into_host_err(self) -> HostError {
        host_err_str(self)
    }
}

impl HostErrMsg for String {
    #[inline]
    fn into_host_err(self) -> HostError {
        host_err_string(self)
    }
}

#[inline]
fn host_err(msg: impl HostErrMsg) -> HostError {
    msg.into_host_err()
}

#[cold]
#[inline(never)]
fn vm_init_err(e: nux_luau_vm::Error) -> ScriptError {
    ScriptError::VmInit(format!("{e:?}"))
}

#[inline(never)]
fn pack_rgba_u32(c: [f32; 4]) -> u32 {
    (((c[3].clamp(0.0, 1.0) * 255.0).round() as u32) << 24)
        | (((c[0].clamp(0.0, 1.0) * 255.0).round() as u32) << 16)
        | (((c[1].clamp(0.0, 1.0) * 255.0).round() as u32) << 8)
        | ((c[2].clamp(0.0, 1.0) * 255.0).round() as u32)
}

#[inline(never)]
fn tbl_get_val(vm: &mut Vm, t: &Table, key: &str) -> Option<Value> {
    t.get::<_, Value>(vm, key).ok()
}

#[inline(never)]
fn tbl_get_f64(vm: &mut Vm, t: &Table, key: &str) -> Option<f64> {
    t.get::<_, f64>(vm, key).ok()
}

#[inline(never)]
fn tbl_get_idx_f64(vm: &mut Vm, t: &Table, idx: i64) -> Option<f64> {
    t.get::<_, f64>(vm, idx).ok()
}

#[inline(never)]
fn tbl_get_opt_str(vm: &mut Vm, t: &Table, key: &str) -> Option<String> {
    t.get::<_, Option<String>>(vm, key).ok().flatten()
}

#[inline(never)]
fn tbl_get_opt_bool(vm: &mut Vm, t: &Table, key: &str) -> Option<bool> {
    match tbl_get_val(vm, t, key)? {
        Value::Boolean(b) => Some(b),
        _ => None,
    }
}

#[cold]
#[inline(never)]
fn count_limit_err(kind: &str, count: usize, max: usize) -> HostError {
    host_err_string(format!("{kind} count {count} exceeds limit ({max})"))
}

#[inline(never)]
fn tbl_get_opt_f32(vm: &mut Vm, t: &Table, key: &str) -> Option<f32> {
    tbl_get_f64(vm, t, key).and_then(finite_f32)
}

#[inline(never)]
fn push_val(ctx: &mut HostCtx<'_>, val: Value) -> Result<usize, HostError> {
    ctx.push(val)?;
    Ok(1)
}

#[inline(never)]
fn set_init_val(vm: &mut Vm, t: &Table, key: &str, val: Value) -> Result<(), ScriptError> {
    t.set(vm, key, val).map_err(vm_init_err)
}

#[inline(never)]
fn tbl_set_val(vm: &mut Vm, t: &Table, key: &str, val: Value) -> Result<(), nux_luau_vm::Error> {
    t.set(vm, key, val)
}

#[inline(never)]
fn tbl_set_str(vm: &mut Vm, t: &Table, key: &str, val: &str) -> Result<(), nux_luau_vm::Error> {
    t.set(vm, key, val)
}

#[inline(never)]
fn arg_string(ctx: &HostCtx<'_>, i: isize) -> Option<String> {
    ctx.with_string_arg(i, |b| std::str::from_utf8(b).ok().map(str::to_owned))
        .flatten()
}

#[inline(never)]
fn arg_opt_table(ctx: &mut HostCtx<'_>, i: isize) -> Option<Table> {
    if !ctx.arg_is_table(i) {
        return None;
    }
    match ctx.value(i).ok()? {
        Value::Table(t) => Some(t),
        _ => None,
    }
}

#[inline(never)]
fn arg_non_neg_usize(ctx: &HostCtx<'_>, i: isize) -> Option<usize> {
    if let Some(n) = ctx.arg_i64(i) {
        return (n >= 0).then_some(n as usize);
    }
    arg_f64_finite(ctx, i)
        .filter(|&n| n >= 0.0)
        .map(|n| n as usize)
}

#[inline(never)]
fn get_optional_fn(vm: &mut Vm, tbl: &Table, key: &str) -> Option<Function> {
    match tbl.get_field::<Value>(vm, key) {
        Ok(Value::Function(f)) => Some(f),
        _ => None,
    }
}

#[inline(never)]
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
    for (k, v) in [
        ("id", f64::from(pointer_id)),
        ("x", f64::from(x)),
        ("y", f64::from(y)),
        ("dx", f64::from(dx)),
        ("dy", f64::from(dy)),
    ] {
        tbl_set_val(vm, &ev, k, Value::Number(v))?;
    }
    let flag = Rc::clone(consumed);
    let consume_fn = vm.create_host_function("PointerEvent.consume", move |_ctx| {
        flag.set(true);
        Ok(0)
    })?;
    tbl_set_val(vm, &ev, "consume", Value::Function(consume_fn))?;
    Ok(ev)
}

#[inline(never)]
fn write_input_into_table(
    vm: &mut Vm,
    self_table: &Table,
    name: &str,
    value: &ScriptInputValue,
    slot_videos: &SharedStringMap<VideoId>,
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
    let val = match value {
        ScriptInputValue::Number(v) => Value::Number(*v),
        ScriptInputValue::Bool(b) => Value::Boolean(*b),
        ScriptInputValue::String(s) => return tbl_set_str(vm, self_table, name, s.as_str()),
        ScriptInputValue::Color(c) => Value::Number(f64::from(*c)),
        ScriptInputValue::Model3d(Some(asset_ref)) => {
            let aid = {
                let w = world.borrow();
                let reg = w.registry.borrow();
                reg.resolve_model(asset_ref)
            };
            if let Some(asset_id) = aid {
                let label = asset_ref.display_label();
                Value::Table(make_model_asset_table(
                    vm,
                    asset_id,
                    &label,
                    &mts.model_asset_mt,
                )?)
            } else {
                // Record unresolved bound model only during initialization so late
                // arrival via `sync_model_asset` can recover without leaking memory.
                world.borrow_mut().record_missing_model(asset_ref);
                Value::Nil
            }
        }
        ScriptInputValue::Model3d(None) | ScriptInputValue::Image(None) => Value::Nil,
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
                            .and_then(|h| tbl_set_val(vm, self_table, name, Value::Table(h)));
                        return match res {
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
                        };
                    }
                    Err(_) => Value::Nil,
                }
            } else {
                Value::Nil
            }
        }
        ScriptInputValue::Image(Some(asset_ref)) => {
            let label = asset_ref.display_label();
            Value::Table(make_image_asset_table(
                vm,
                "image",
                Some(asset_ref),
                &label,
                None,
                &mts.image_asset_mt,
            )?)
        }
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
            Value::Table(make_image_asset_table(
                vm,
                "video",
                Some(asset_ref),
                &label,
                vid_binding,
                &mts.image_asset_mt,
            )?)
        }
        ScriptInputValue::Video(None) => {
            world.borrow_mut().clear_video_input(name);
            Value::Nil
        }
        ScriptInputValue::Artboard(_) | ScriptInputValue::Trigger(_) => return Ok(()),
    };
    tbl_set_val(vm, self_table, name, val)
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

fn val_string(vm: &mut Vm, v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => s.to_str(vm).ok(),
        _ => None,
    }
}

#[inline(never)]
fn extract_vec3(vm: &mut Vm, v: &Value) -> Option<[f32; 3]> {
    match v {
        Value::Vector(arr) => {
            if arr.iter().all(|c| c.is_finite()) {
                Some(*arr)
            } else {
                None
            }
        }
        Value::UserData(ud) => ud
            .get_copy::<Scene3dQuat>(vm)
            .ok()
            .map(|q| [q.0[0], q.0[1], q.0[2]]),
        Value::Table(t) => {
            let read_comp =
                |vm: &mut Vm, named: &str, idx: i64, default: Option<f32>| -> Option<f32> {
                    match tbl_get_val(vm, t, named) {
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

#[inline(never)]
fn parse_opt_non_neg_f32_arg(ctx: &HostCtx<'_>, i: isize, default: f32) -> Option<f32> {
    if ctx.arg_is_nil(i) {
        Some(default)
    } else {
        arg_f32(ctx, i).filter(|&d| d >= 0.0)
    }
}

#[inline(never)]
fn parse_opt_mask_arg(ctx: &HostCtx<'_>, i: isize) -> Option<u32> {
    if ctx.arg_is_nil(i) {
        return Some(u32::MAX);
    }
    if let Some(iv) = ctx.arg_i64(i) {
        return u32::try_from(iv).ok();
    }
    if let Some(n) = ctx.arg_f64(i)
        && n.is_finite()
        && n >= 0.0
        && n <= f64::from(u32::MAX)
        && n.fract() == 0.0
    {
        return Some(n as u32);
    }
    None
}

#[inline(never)]
fn extract_scale(vm: &mut Vm, v: &Value) -> Option<[f32; 3]> {
    match v {
        Value::Number(n) => finite_f32(*n).map(|s| [s, s, s]),
        Value::Integer(i) => finite_f32(*i as f64).map(|s| [s, s, s]),
        _ => extract_vec3(vm, v),
    }
}

#[inline(never)]
fn extract_quat(vm: &mut Vm, v: &Value) -> Option<Quat> {
    if let Value::UserData(ud) = v {
        return ud.get_copy::<Scene3dQuat>(vm).ok().map(|q| q.0);
    }
    let Value::Table(t) = v else {
        return None;
    };
    let x = tbl_get_f64(vm, t, "x").and_then(finite_f32)?;
    let y = tbl_get_f64(vm, t, "y").and_then(finite_f32)?;
    let z = tbl_get_f64(vm, t, "z").and_then(finite_f32)?;
    let w = tbl_get_f64(vm, t, "w").and_then(finite_f32)?;
    Some(quat::normalize([x, y, z, w]))
}

#[inline(never)]
fn extract_mat4(vm: &mut Vm, v: &Value) -> Option<Matrix> {
    let Value::Table(t) = v else {
        return None;
    };
    let mut m = [0.0f32; 16];
    for (i, slot) in m.iter_mut().enumerate() {
        *slot = tbl_get_idx_f64(vm, t, (i + 1) as i64).and_then(finite_f32)?;
    }
    Some(m)
}

#[inline(never)]
fn read_color_channel(vm: &mut Vm, t: &Table, k1: &str, k2: &str, idx: i64) -> Option<f32> {
    tbl_get_f64(vm, t, k1)
        .and_then(finite_f32)
        .or_else(|| tbl_get_f64(vm, t, k2).and_then(finite_f32))
        .or_else(|| tbl_get_idx_f64(vm, t, idx).and_then(finite_f32))
}

/// Extracts RGBA in `0..1` (sRGB color space for tint / clear / uniform).
#[inline(never)]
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
        Value::UserData(ud) => ud.get_copy::<Scene3dQuat>(vm).ok().map(|q| q.0),
        Value::Table(t) => {
            let r = read_color_channel(vm, t, "r", "x", 1)?;
            let g = read_color_channel(vm, t, "g", "y", 2)?;
            let b = read_color_channel(vm, t, "b", "z", 3)?;
            let a = read_color_channel(vm, t, "a", "w", 4).unwrap_or(1.0);
            Some([r, g, b, a])
        }
        _ => None,
    }
}

#[inline(never)]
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

#[inline(never)]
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

const HANDLE_KIND_ENTITY: u8 = 0;
const HANDLE_KIND_MESH: u8 = 1;
const HANDLE_KIND_BATCH: u8 = 2;
const HANDLE_KIND_MATERIAL: u8 = 3;
const HANDLE_KIND_LIGHT: u8 = 4;

#[inline(never)]
fn read_handle_arg_kind(
    ctx: &mut HostCtx<'_>,
    i: isize,
    keys: &Scene3dKeys,
    kind: u8,
) -> Option<(u32, u32)> {
    let (expected, expected_str) = match kind {
        HANDLE_KIND_ENTITY => (keys.entity(), "entity"),
        HANDLE_KIND_MESH => (keys.mesh(), "mesh"),
        HANDLE_KIND_BATCH => (keys.batch(), "batch"),
        HANDLE_KIND_MATERIAL => (keys.material(), "material"),
        _ => (keys.light(), "light"),
    };
    if ctx.table_raw_field_equals(i, keys.kind(), expected)
        && let (Some(slot), Some(gen_val)) = (
            ctx.table_raw_field_number(i, keys.slot()),
            ctx.table_raw_field_number(i, keys.gen_key()),
        )
    {
        return Some((slot as u32, gen_val as u32));
    }
    if !ctx.arg_is_table(i) {
        return None;
    }
    let v = ctx.value(i).ok()?;
    let Value::Table(t) = v else { return None };
    if tbl_get_opt_str(ctx, &t, "_kind").as_deref() != Some(expected_str) {
        return None;
    }
    let slot = tbl_get_f64(ctx, &t, "_slot")? as u32;
    let generation = tbl_get_f64(ctx, &t, "_gen")? as u32;
    Some((slot, generation))
}

#[inline(never)]
fn handle_eq_op(ctx: &mut HostCtx<'_>, kind: u8) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let a = read_handle_arg_kind(ctx, 1, &state.mts.keys, kind);
    let b = read_handle_arg_kind(ctx, 2, &state.mts.keys, kind);
    push_val(ctx, Value::Boolean(a.is_some() && a == b))
}

#[inline]
fn read_entity_handle_arg(
    ctx: &mut HostCtx<'_>,
    i: isize,
    keys: &Scene3dKeys,
) -> Option<Entity3dHandle> {
    let (slot, generation) = read_handle_arg_kind(ctx, i, keys, HANDLE_KIND_ENTITY)?;
    Some(Entity3dHandle { slot, generation })
}

#[inline]
fn read_mesh_handle_arg(
    ctx: &mut HostCtx<'_>,
    i: isize,
    keys: &Scene3dKeys,
) -> Option<Mesh3dHandle> {
    let (slot, generation) = read_handle_arg_kind(ctx, i, keys, HANDLE_KIND_MESH)?;
    Some(Mesh3dHandle { slot, generation })
}

#[inline]
fn read_batch_handle_arg(
    ctx: &mut HostCtx<'_>,
    i: isize,
    keys: &Scene3dKeys,
) -> Option<Batch3dHandle> {
    let (slot, generation) = read_handle_arg_kind(ctx, i, keys, HANDLE_KIND_BATCH)?;
    Some(Batch3dHandle { slot, generation })
}

#[inline]
fn read_material_handle_arg(
    ctx: &mut HostCtx<'_>,
    i: isize,
    keys: &Scene3dKeys,
) -> Option<Material3dHandle> {
    let (slot, generation) = read_handle_arg_kind(ctx, i, keys, HANDLE_KIND_MATERIAL)?;
    Some(Material3dHandle { slot, generation })
}

#[inline]
fn read_light_handle_arg(
    ctx: &mut HostCtx<'_>,
    i: isize,
    keys: &Scene3dKeys,
) -> Option<Light3dHandle> {
    let (slot, generation) = read_handle_arg_kind(ctx, i, keys, HANDLE_KIND_LIGHT)?;
    Some(Light3dHandle { slot, generation })
}

#[inline(never)]
fn extract_vec3_arg_raw(ctx: &HostCtx<'_>, i: isize, keys: &Scene3dKeys) -> Option<[f32; 3]> {
    if let Some(arr) = ctx.arg_vector(i) {
        return arr.iter().all(|c| c.is_finite()).then_some(arr);
    }
    if let Some(q) = read_quat_userdata_arg(ctx, i) {
        return Some([q[0], q[1], q[2]]);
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
        let x = read_comp(keys.x(), 1, None)?;
        let y = read_comp(keys.y(), 2, None)?;
        let z = read_comp(keys.z(), 3, Some(0.0))?;
        return Some([x, y, z]);
    }
    None
}

#[inline(never)]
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

#[inline(never)]
fn extract_vec3_or_xyz_args(
    ctx: &mut HostCtx<'_>,
    start: isize,
    keys: &Scene3dKeys,
) -> Option<[f32; 3]> {
    if (ctx.top() as isize) >= start + 2 {
        match (
            arg_f32(ctx, start),
            arg_f32(ctx, start + 1),
            arg_f32(ctx, start + 2),
        ) {
            (Some(x), Some(y), Some(z)) => Some([x, y, z]),
            _ => None,
        }
    } else {
        extract_vec3_arg(ctx, start, keys)
    }
}

#[inline(never)]
fn extract_scale_arg(ctx: &mut HostCtx<'_>, i: isize, keys: &Scene3dKeys) -> Option<[f32; 3]> {
    if let Some(s) = arg_f32(ctx, i) {
        return Some([s, s, s]);
    }
    extract_vec3_arg(ctx, i, keys)
}

#[inline]
fn stack_arg_pos(ctx: &HostCtx<'_>, i: isize) -> Option<usize> {
    if i > 0 {
        usize::try_from(i).ok()
    } else if i < 0 {
        let top = isize::try_from(ctx.top()).ok()?;
        let pos = top.checked_add(i)?.checked_add(1)?;
        (pos >= 1).then_some(pos as usize)
    } else {
        None
    }
}

#[inline]
fn read_quat_userdata_arg(ctx: &HostCtx<'_>, i: isize) -> Option<Quat> {
    let n = stack_arg_pos(ctx, i)?;
    let cell = ctx.to_userdata_tagged::<Scene3dQuat>(n, QUAT_USERDATA_TAG)?;
    let q = cell.try_borrow().ok()?.0;
    Some(q)
}

#[inline(never)]
fn extract_quat_arg(ctx: &mut HostCtx<'_>, i: isize, keys: &Scene3dKeys) -> Option<Quat> {
    if let Some(q) = read_quat_userdata_arg(ctx, i) {
        return Some(q);
    }
    if let (Some(x), Some(y), Some(z), Some(w)) = (
        ctx.table_raw_field_number(i, keys.x()).and_then(finite_f32),
        ctx.table_raw_field_number(i, keys.y()).and_then(finite_f32),
        ctx.table_raw_field_number(i, keys.z()).and_then(finite_f32),
        ctx.table_raw_field_number(i, keys.w()).and_then(finite_f32),
    ) {
        return Some(quat::normalize([x, y, z, w]));
    }
    if !ctx.arg_is_table(i) {
        return None;
    }
    let val = ctx.value(i).ok()?;
    extract_quat(ctx, &val)
}

#[inline]
fn extract_quat_arg_fast_or_state(
    ctx: &mut HostCtx<'_>,
    i: isize,
) -> Result<Option<Quat>, HostError> {
    if let Some(q) = read_quat_userdata_arg(ctx, i) {
        return Ok(Some(q));
    }
    if !ctx.arg_is_table(i) {
        return Ok(None);
    }
    let state = host_state(ctx)?;
    Ok(extract_quat_arg(ctx, i, &state.mts.keys))
}

#[inline]
fn extract_vec3_arg_fast_or_state(
    ctx: &mut HostCtx<'_>,
    i: isize,
) -> Result<Option<[f32; 3]>, HostError> {
    if let Some(arr) = ctx.arg_vector(i) {
        return Ok(arr.iter().all(|c| c.is_finite()).then_some(arr));
    }
    if let Some(q) = read_quat_userdata_arg(ctx, i) {
        return Ok(Some([q[0], q[1], q[2]]));
    }
    if !ctx.arg_is_table(i) {
        return Ok(None);
    }
    let state = host_state(ctx)?;
    Ok(extract_vec3_arg(ctx, i, &state.mts.keys))
}

#[inline(never)]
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

#[inline(never)]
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
    if let Some(q) = read_quat_userdata_arg(ctx, i) {
        return Some(q);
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
        let r = read_chan(keys.r(), keys.x(), 1, None)?;
        let g = read_chan(keys.g(), keys.y(), 2, None)?;
        let b = read_chan(keys.b(), keys.z(), 3, None)?;
        let a = read_chan(keys.a(), keys.w(), 4, Some(1.0))?;
        return Some([r, g, b, a]);
    }
    None
}

#[inline(never)]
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

#[inline(never)]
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

#[inline(never)]
fn push_quat(ctx: &mut HostCtx<'_>, q: Quat) -> Result<(), HostError> {
    debug_assert!(q.iter().all(|c| c.is_finite()));
    ctx.push_userdata_tagged(Scene3dQuat(q), QUAT_USERDATA_TAG)
}

#[inline(never)]
fn push_mat4(ctx: &mut HostCtx<'_>, m: Matrix, mt: &Table) -> Result<(), HostError> {
    let vals = m.map(f64::from);
    ctx.push_table_array_f64(&vals, Some(mt))
}

#[inline(never)]
fn push_bounds(
    ctx: &mut HostCtx<'_>,
    min_v: [f32; 3],
    max_v: [f32; 3],
    keys: &Scene3dKeys,
) -> Result<(), HostError> {
    ctx.push_table_fields(
        &[
            (keys.min_key(), Value::Vector(min_v)),
            (keys.max_key(), Value::Vector(max_v)),
        ],
        None,
    )
}

#[inline(never)]
fn check_buf_count(
    byte_len: usize,
    elem_bytes: usize,
    kind: &str,
    max_elements: usize,
    align_err: &str,
) -> Result<usize, HostError> {
    if byte_len % elem_bytes != 0 {
        return Err(host_err(align_err));
    }
    let count = byte_len / elem_bytes;
    if count > max_elements {
        return Err(count_limit_err(kind, count, max_elements));
    }
    Ok(count)
}

#[inline(never)]
fn read_f32_le_chunk(chunk: &[u8], out: &mut [f32], nan_err: &str) -> Result<(), HostError> {
    for (bytes, dst) in chunk.chunks_exact(4).zip(out.iter_mut()) {
        let v = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        if !v.is_finite() {
            return Err(host_err(nan_err));
        }
        *dst = v;
    }
    Ok(())
}

#[inline(never)]
fn extract_vec3_list_bytes(bytes: &[u8], max_elements: usize) -> Result<Vec<[f32; 3]>, HostError> {
    let count = check_buf_count(
        bytes.len(),
        12,
        "vertex",
        max_elements,
        "position/normal buffer byte length must be a multiple of 12 (f32x3)",
    )?;
    let mut out = Vec::with_capacity(count);
    for chunk in bytes.chunks_exact(12) {
        let mut v = [0.0f32; 3];
        read_f32_le_chunk(chunk, &mut v, "buffer contains non-finite vec3 component")?;
        out.push(v);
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
    tbl_set_str(vm, &t, "_kind", kind)?;
    tbl_set_val(vm, &t, "_slot", Value::Number(f64::from(slot)))?;
    tbl_set_val(vm, &t, "_gen", Value::Number(f64::from(generation)))?;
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

#[inline(never)]
fn make_model_asset_table(
    vm: &mut Vm,
    asset_id: u32,
    path: &str,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    let t = vm.create_table()?;
    tbl_set_str(vm, &t, "_kind", "model")?;
    tbl_set_val(vm, &t, "_asset_id", Value::Number(f64::from(asset_id)))?;
    tbl_set_str(vm, &t, "_path", path)?;
    t.set_metatable(vm, Some(mt))?;
    Ok(t)
}

#[inline(never)]
fn make_image_asset_table(
    vm: &mut Vm,
    kind: &str,
    asset_ref: Option<&ScriptAssetRef>,
    path: &str,
    video_binding: Option<(VideoId, u64)>,
    mt: &Table,
) -> Result<Table, nux_luau_vm::Error> {
    let t = vm.create_table()?;
    tbl_set_str(vm, &t, "_kind", kind)?;
    tbl_set_str(vm, &t, "_path", path)?;
    if let Some(ScriptAssetRef::Id(aid)) = asset_ref {
        tbl_set_val(vm, &t, "_asset_id", Value::Number(f64::from(*aid)))?;
    }
    if let Some((vid, token)) = video_binding
        && vid.is_some()
    {
        tbl_set_val(vm, &t, "_video_id", Value::Number(f64::from(vid.0)))?;
        tbl_set_val(vm, &t, "_video_token", Value::Number(token as f64))?;
    }
    t.set_metatable(vm, Some(mt))?;
    Ok(t)
}

#[inline(never)]
fn make_audio_clip_table(vm: &mut Vm, path: &str, mt: &Table) -> Result<Table, nux_luau_vm::Error> {
    let t = vm.create_table()?;
    tbl_set_str(vm, &t, "_kind", "audio")?;
    tbl_set_str(vm, &t, "_path", path)?;
    t.set_metatable(vm, Some(mt))?;
    Ok(t)
}

#[inline(never)]
fn read_handle_table(vm: &mut Vm, v: &Value, expected_kind: &str) -> Option<(u32, u32)> {
    let Value::Table(t) = v else { return None };
    if tbl_get_opt_str(vm, t, "_kind").as_deref() != Some(expected_kind) {
        return None;
    }
    let slot = tbl_get_f64(vm, t, "_slot")? as u32;
    let generation = tbl_get_f64(vm, t, "_gen")? as u32;
    Some((slot, generation))
}

fn read_entity_handle(vm: &mut Vm, v: &Value) -> Option<Entity3dHandle> {
    let (slot, generation) = read_handle_table(vm, v, "entity")?;
    Some(Entity3dHandle { slot, generation })
}

fn read_material_handle(vm: &mut Vm, v: &Value) -> Option<Material3dHandle> {
    let (slot, generation) = read_handle_table(vm, v, "material")?;
    Some(Material3dHandle { slot, generation })
}

#[inline(never)]
fn read_geometry_source(vm: &mut Vm, v: Option<&Value>, normalize: bool) -> EntityGeometrySource {
    let Some(Value::Table(t)) = v else {
        return EntityGeometrySource::Empty;
    };
    let kind = tbl_get_opt_str(vm, t, "_kind");
    match kind.as_deref() {
        Some("model") => {
            if let Some(aid) = tbl_get_f64(vm, t, "_asset_id") {
                EntityGeometrySource::Model {
                    asset_id: aid as u32,
                    normalize,
                }
            } else {
                EntityGeometrySource::Empty
            }
        }
        Some("mesh") => {
            if let (Some(slot), Some(generation)) =
                (tbl_get_f64(vm, t, "_slot"), tbl_get_f64(vm, t, "_gen"))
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

#[inline(never)]
fn read_u16_indices(bytes: &[u8], max_elements: usize) -> Result<Vec<u32>, HostError> {
    let count = check_buf_count(
        bytes.len(),
        2,
        "index",
        max_elements,
        "u16 indices buffer byte length must be a multiple of 2",
    )?;
    let mut out = Vec::with_capacity(count);
    for chunk in bytes.chunks_exact(2) {
        out.push(u32::from(u16::from_le_bytes([chunk[0], chunk[1]])));
    }
    Ok(out)
}

#[inline(never)]
fn read_u32_indices(bytes: &[u8], max_elements: usize) -> Result<Vec<u32>, HostError> {
    let count = check_buf_count(
        bytes.len(),
        4,
        "index",
        max_elements,
        "u32 indices buffer byte length must be a multiple of 4",
    )?;
    let mut out = Vec::with_capacity(count);
    for chunk in bytes.chunks_exact(4) {
        out.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IndexBufferFormat {
    Auto,
    U16,
    U32,
}

#[inline(never)]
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
                        return Err(count_limit_err("vertex", len, max_elements));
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
                        return Err(count_limit_err("vertex", count, max_elements));
                    }
                    let mut out = Vec::with_capacity(count);
                    for i in (1..=len).step_by(3) {
                        let x = tbl_get_idx_f64(vm, t, i as i64).and_then(finite_f32);
                        let y = tbl_get_idx_f64(vm, t, (i + 1) as i64).and_then(finite_f32);
                        let z = tbl_get_idx_f64(vm, t, (i + 2) as i64).and_then(finite_f32);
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

#[inline(never)]
fn extract_vec2_list(
    vm: &mut Vm,
    val: &Value,
    max_elements: usize,
) -> Result<Vec<[f32; 2]>, HostError> {
    match val {
        Value::Buffer(buf) => buf
            .with_bytes(vm, |bytes| {
                let count = check_buf_count(
                    bytes.len(),
                    8,
                    "uv",
                    max_elements,
                    "uv buffer byte length must be a multiple of 8 (f32x2)",
                )?;
                let mut out = Vec::with_capacity(count);
                for chunk in bytes.chunks_exact(8) {
                    let mut uv = [0.0f32; 2];
                    read_f32_le_chunk(chunk, &mut uv, "uv buffer contains non-finite value")?;
                    out.push(uv);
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
                    return Err(count_limit_err("uv", len, max_elements));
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
                    return Err(count_limit_err("uv", count, max_elements));
                }
                let mut out = Vec::with_capacity(count);
                for i in (1..=len).step_by(2) {
                    let u = tbl_get_idx_f64(vm, t, i as i64).and_then(finite_f32);
                    let v = tbl_get_idx_f64(vm, t, (i + 1) as i64).and_then(finite_f32);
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

#[inline(never)]
fn extract_color_list(
    vm: &mut Vm,
    val: &Value,
    max_elements: usize,
) -> Result<Vec<[f32; 4]>, HostError> {
    match val {
        Value::Buffer(buf) => buf
            .with_bytes(vm, |bytes| {
                let count = check_buf_count(
                    bytes.len(),
                    16,
                    "color",
                    max_elements,
                    "color buffer byte length must be a multiple of 16 (f32x4)",
                )?;
                let mut out = Vec::with_capacity(count);
                for chunk in bytes.chunks_exact(16) {
                    let mut rgba = [0.0f32; 4];
                    read_f32_le_chunk(chunk, &mut rgba, "color buffer contains non-finite value")?;
                    out.push(rgba);
                }
                Ok(out)
            })
            .map_err(HostError::from)?,
        Value::Table(t) => {
            let len = t.len(vm).map_err(HostError::from)?.max(0.0) as usize;
            if len > max_elements {
                return Err(count_limit_err("color", len, max_elements));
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

#[inline(never)]
fn extract_index_list(
    vm: &mut Vm,
    val: &Value,
    format: IndexBufferFormat,
    vertex_count: usize,
    max_elements: usize,
) -> Result<Vec<u32>, HostError> {
    match val {
        Value::Buffer(buf) => buf
            .with_bytes(vm, |bytes| match format {
                IndexBufferFormat::U16 => read_u16_indices(bytes, max_elements),
                IndexBufferFormat::U32 => read_u32_indices(bytes, max_elements),
                IndexBufferFormat::Auto => {
                    if bytes.len() % 2 != 0 {
                        return Err(host_err(
                            "indices buffer byte length must be a multiple of 2 (u16) or 4 (u32)",
                        ));
                    }
                    if bytes.len() % 4 != 0 {
                        return read_u16_indices(bytes, max_elements);
                    }
                    let u32_out = read_u32_indices(bytes, max_elements)?;
                    let u32_all_valid = u32_out.iter().all(|&idx| (idx as usize) < vertex_count);
                    if !u32_all_valid && bytes.len() / 2 <= max_elements {
                        let u16_out = read_u16_indices(bytes, max_elements)?;
                        if u16_out.iter().all(|&idx| (idx as usize) < vertex_count) {
                            return Ok(u16_out);
                        }
                    }
                    Ok(u32_out)
                }
            })
            .map_err(HostError::from)?,
        Value::Table(t) => {
            let len = t.len(vm).map_err(HostError::from)?.max(0.0) as usize;
            if len > max_elements {
                return Err(count_limit_err("index", len, max_elements));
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
    set_init_val(vm, &mt, "__index", Value::Table(methods))?;
    if let Some((debug_name, eq_fn)) = eq_entry {
        let f = vm.create_fn(debug_name, eq_fn).map_err(vm_init_err)?;
        set_init_val(vm, &mt, "__eq", Value::Function(f))?;
    }
    Ok(mt)
}

fn build_metatables(
    vm: &mut Vm,
    world: &Rc<RefCell<Scene3dWorld>>,
) -> Result<Scene3dMetatables, ScriptError> {
    let keys = Rc::new(Scene3dKeys::new(vm)?);
    let mat4_mt = build_mat4_metatable(vm)?;
    let quat_methods = build_quat_metatable(vm)?;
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
        quat_methods,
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

#[inline(never)]
fn mat4_op(ctx: &mut HostCtx<'_>, op: u8) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let mt = &state.mts.mat4_mt;
    let m = match op {
        0 => {
            // mul
            let Some(a) = extract_mat4_arg(ctx, 1) else {
                return Err(host_err("Mat4:mul expected Mat4"));
            };
            if let Some(b) = extract_mat4_arg(ctx, 2) {
                model_math::multiply(&a, &b)
            } else if let Some(p) = extract_vec3_arg(ctx, 2, keys) {
                return push_val(ctx, Value::Vector(model_math::transform_point(&a, p)));
            } else {
                return Err(host_err("Mat4 multiply expected Mat4 or vector"));
            }
        }
        1 => {
            // invert
            let Some(inv) = extract_mat4_arg(ctx, 1).and_then(|a| spatial::invert_mat4(&a)) else {
                return push_val(ctx, Value::Nil);
            };
            inv
        }
        2 | 3 => {
            // transformPoint / transformDir
            let v = match (extract_mat4_arg(ctx, 1), extract_vec3_arg(ctx, 2, keys)) {
                (Some(a), Some(p)) if op == 2 => model_math::transform_point(&a, p),
                (Some(a), Some(v)) => [
                    a[0] * v[0] + a[4] * v[1] + a[8] * v[2],
                    a[1] * v[0] + a[5] * v[1] + a[9] * v[2],
                    a[2] * v[0] + a[6] * v[1] + a[10] * v[2],
                ],
                _ => [0.0; 3],
            };
            return push_val(ctx, Value::Vector(v));
        }
        4 => model_math::IDENTITY,
        5 => {
            // trs
            let pos = extract_vec3_arg(ctx, 1, keys).unwrap_or([0.0; 3]);
            let rot = extract_quat_arg(ctx, 2, keys).unwrap_or(quat::IDENTITY);
            let scale = extract_scale_arg(ctx, 3, keys).unwrap_or([1.0; 3]);
            model_math::trs(pos, rot, scale)
        }
        6 => {
            // fromTranslation
            let p = extract_vec3_arg(ctx, 1, keys).unwrap_or([0.0; 3]);
            model_math::trs(p, quat::IDENTITY, [1.0; 3])
        }
        7 => {
            // fromScale
            let s = extract_scale_arg(ctx, 1, keys).unwrap_or([1.0; 3]);
            model_math::trs([0.0; 3], quat::IDENTITY, s)
        }
        8..=10 => {
            // fromRotationX / Y / Z
            let axis = match op {
                8 => [1.0, 0.0, 0.0],
                9 => [0.0, 1.0, 0.0],
                _ => [0.0, 0.0, 1.0],
            };
            let a = arg_f32(ctx, 1).unwrap_or(0.0);
            quat::to_matrix(quat::from_axis_angle(axis, a))
        }
        11 => {
            // lookAt
            let eye = extract_vec3_arg(ctx, 1, keys).unwrap_or([0.0, 0.0, 4.0]);
            let target = extract_vec3_arg(ctx, 2, keys).unwrap_or([0.0; 3]);
            let up = extract_vec3_arg(ctx, 3, keys).unwrap_or([0.0, 1.0, 0.0]);
            spatial::look_at_matrix(eye, target, up)
        }
        12 => {
            // perspective
            let fov = arg_f32(ctx, 1).unwrap_or(40.0).clamp(1.0, 175.0);
            let aspect = arg_f32(ctx, 2).unwrap_or(1.0).max(1e-4);
            let near = arg_f32(ctx, 3).unwrap_or(0.05).max(1e-4);
            let far = arg_f32(ctx, 4).unwrap_or(200.0).max(near + 0.01);
            spatial::perspective_matrix(fov.to_radians(), aspect, near, far)
        }
        _ => {
            // ortho
            let hw = arg_f32(ctx, 1).unwrap_or(5.0).max(1e-3);
            let hh = arg_f32(ctx, 2).unwrap_or(5.0).max(1e-3);
            let near = arg_f32(ctx, 3).unwrap_or(0.05).max(1e-4);
            let far = arg_f32(ctx, 4).unwrap_or(200.0).max(near + 0.01);
            spatial::ortho_matrix(hw, hh, near, far)
        }
    };
    push_mat4(ctx, m, mt)?;
    Ok(1)
}

fn mat4_mul(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mat4_op(ctx, 0)
}
fn mat4_invert(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mat4_op(ctx, 1)
}
fn mat4_transform_point(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mat4_op(ctx, 2)
}
fn mat4_transform_dir(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mat4_op(ctx, 3)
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
    set_init_val(vm, &methods, "mul", Value::Function(mul_fn.clone()))?;
    set_init_val(vm, &methods, "multiply", Value::Function(mul_fn.clone()))?;
    set_init_val(vm, &methods, "invert", Value::Function(inv_fn.clone()))?;
    set_init_val(vm, &methods, "inverse", Value::Function(inv_fn))?;
    vm.register_named_fns(&methods, MAT4_EXTRA_METHODS)
        .map_err(vm_init_err)?;
    set_init_val(vm, &mt, "__index", Value::Table(methods))?;
    set_init_val(vm, &mt, "__mul", Value::Function(mul_fn))?;
    Ok(mt)
}

#[inline(never)]
fn quat_op(ctx: &mut HostCtx<'_>, op: u8) -> Result<usize, HostError> {
    let q = match op {
        0 => {
            // mul
            let Some(a) = extract_quat_arg_fast_or_state(ctx, 1)? else {
                return Err(host_err("Quat:mul expected Quat"));
            };
            if let Some(b) = extract_quat_arg_fast_or_state(ctx, 2)? {
                quat::mul(a, b)
            } else if let Some(p) = extract_vec3_arg_fast_or_state(ctx, 2)? {
                return push_val(ctx, Value::Vector(quat::rotate_vec(a, p)));
            } else {
                return Err(host_err("Quat multiply expected Quat or vector"));
            }
        }
        1 => quat::normalize(extract_quat_arg_fast_or_state(ctx, 1)?.unwrap_or(quat::IDENTITY)),
        2 => quat::inverse(extract_quat_arg_fast_or_state(ctx, 1)?.unwrap_or(quat::IDENTITY)),
        3 => {
            let q = extract_quat_arg_fast_or_state(ctx, 1)?.unwrap_or(quat::IDENTITY);
            let v = extract_vec3_arg_fast_or_state(ctx, 2)?.unwrap_or([0.0; 3]);
            return push_val(ctx, Value::Vector(quat::rotate_vec(q, v)));
        }
        4 => {
            let q = extract_quat_arg_fast_or_state(ctx, 1)?.unwrap_or(quat::IDENTITY);
            return push_val(ctx, Value::Vector(quat::to_euler_yxz(q)));
        }
        5 => {
            let state = host_state(ctx)?;
            let q = extract_quat_arg(ctx, 1, &state.mts.keys).unwrap_or(quat::IDENTITY);
            push_mat4(ctx, quat::to_matrix(q), &state.mts.mat4_mt)?;
            return Ok(1);
        }
        6 => quat::IDENTITY,
        7 => {
            let [rx, ry, rz] = if ctx.top() >= 3 {
                [
                    arg_f32(ctx, 1).unwrap_or(0.0),
                    arg_f32(ctx, 2).unwrap_or(0.0),
                    arg_f32(ctx, 3).unwrap_or(0.0),
                ]
            } else {
                extract_vec3_arg_fast_or_state(ctx, 1)?.unwrap_or([0.0; 3])
            };
            quat::from_euler_yxz(rx, ry, rz)
        }
        8 => {
            let axis = extract_vec3_arg_fast_or_state(ctx, 1)?.unwrap_or([0.0, 1.0, 0.0]);
            let angle = arg_f32(ctx, 2).unwrap_or(0.0);
            quat::from_axis_angle(axis, angle)
        }
        9 => {
            let fwd = extract_vec3_arg_fast_or_state(ctx, 1)?.unwrap_or([0.0, 0.0, -1.0]);
            let up = extract_vec3_arg_fast_or_state(ctx, 2)?.unwrap_or([0.0, 1.0, 0.0]);
            quat::look_rotation(fwd, up)
        }
        _ => {
            let a = extract_quat_arg_fast_or_state(ctx, 1)?.unwrap_or(quat::IDENTITY);
            let b = extract_quat_arg_fast_or_state(ctx, 2)?.unwrap_or(quat::IDENTITY);
            let t_val = arg_f32(ctx, 3).unwrap_or(0.0);
            quat::slerp(a, b, t_val)
        }
    };
    push_quat(ctx, q)?;
    Ok(1)
}

fn quat_mul(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    quat_op(ctx, 0)
}
fn quat_normalize(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    quat_op(ctx, 1)
}
fn quat_inverse(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    quat_op(ctx, 2)
}
fn quat_rotate(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    quat_op(ctx, 3)
}
fn quat_to_euler(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    quat_op(ctx, 4)
}
fn quat_to_matrix(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    quat_op(ctx, 5)
}

fn quat_index(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let Some(q) = read_quat_userdata_arg(ctx, 1) else {
        return Err(host_err("Quat.__index expected Quat"));
    };
    enum IndexRes {
        Component(f32),
        Method,
        Nil,
    }
    let res = ctx
        .with_string_arg(2, |bytes| match bytes {
            b"x" => IndexRes::Component(q[0]),
            b"y" => IndexRes::Component(q[1]),
            b"z" => IndexRes::Component(q[2]),
            b"w" => IndexRes::Component(q[3]),
            b"mul" | b"normalize" | b"inverse" | b"rotate" | b"toEuler" | b"toMatrix" => {
                IndexRes::Method
            }
            _ => IndexRes::Nil,
        })
        .unwrap_or(IndexRes::Nil);
    match res {
        IndexRes::Component(v) => push_val(ctx, Value::Number(f64::from(v))),
        IndexRes::Method => {
            let state = host_state(ctx)?;
            let key = ctx.value(2)?;
            let val: Value = state
                .mts
                .quat_methods
                .raw_get(ctx, key)
                .map_err(HostError::from)?;
            push_val(ctx, val)
        }
        IndexRes::Nil => push_val(ctx, Value::Nil),
    }
}

fn quat_namecall(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let op = ctx.with_namecall_method(|name| match name {
        Some(b"mul") => Ok(0u8),
        Some(b"normalize") => Ok(1u8),
        Some(b"inverse") => Ok(2u8),
        Some(b"rotate") => Ok(3u8),
        Some(b"toEuler") => Ok(4u8),
        Some(b"toMatrix") => Ok(5u8),
        Some(other) => Err(format!(
            "attempt to call missing method '{}' of Quat",
            String::from_utf8_lossy(other)
        )),
        None => Err("attempt to call missing method of Quat".to_owned()),
    });
    match op {
        Ok(op) => quat_op(ctx, op),
        Err(msg) => Err(host_err(msg)),
    }
}

const QUAT_EXTRA_METHODS: &[(&str, &str, NativeHostFn)] = &[
    ("normalize", "Quat.normalize", quat_normalize),
    ("inverse", "Quat.inverse", quat_inverse),
    ("rotate", "Quat.rotate", quat_rotate),
    ("toEuler", "Quat.toEuler", quat_to_euler),
    ("toMatrix", "Quat.toMatrix", quat_to_matrix),
];

fn build_quat_metatable(vm: &mut Vm) -> Result<Table, ScriptError> {
    if vm.is_tag_in_use(QUAT_USERDATA_TAG) {
        return Err(ScriptError::VmInit(format!(
            "scene3d Quat userdata tag {QUAT_USERDATA_TAG} is already in use"
        )));
    }
    let mt = vm.create_table().map_err(vm_init_err)?;
    let methods = vm.create_table().map_err(vm_init_err)?;
    let mul_fn = vm.create_fn("Quat.mul", quat_mul).map_err(vm_init_err)?;
    set_init_val(vm, &methods, "mul", Value::Function(mul_fn.clone()))?;
    vm.register_named_fns(&methods, QUAT_EXTRA_METHODS)
        .map_err(vm_init_err)?;
    methods.set_readonly(vm, true).map_err(vm_init_err)?;

    let type_name = vm.create_string(b"Quat").map_err(vm_init_err)?;
    let index_fn = vm
        .create_fn("Quat.__index", quat_index)
        .map_err(vm_init_err)?;
    let namecall_fn = vm
        .create_fn("Quat.__namecall", quat_namecall)
        .map_err(vm_init_err)?;
    set_init_val(vm, &mt, "__type", Value::String(type_name))?;
    set_init_val(vm, &mt, "__index", Value::Function(index_fn))?;
    set_init_val(vm, &mt, "__namecall", Value::Function(namecall_fn))?;
    set_init_val(vm, &mt, "__mul", Value::Function(mul_fn))?;
    mt.set_readonly(vm, true).map_err(vm_init_err)?;

    vm.set_tag_metatable(QUAT_USERDATA_TAG, Some(&mt))
        .map_err(vm_init_err)?;
    vm.register_direct_fields::<Scene3dQuat>(
        QUAT_USERDATA_TAG,
        &[
            ("x", |q| f64::from(q.0[0])),
            ("y", |q| f64::from(q.0[1])),
            ("z", |q| f64::from(q.0[2])),
            ("w", |q| f64::from(q.0[3])),
        ],
    )
    .map_err(vm_init_err)?;
    Ok(methods)
}

#[inline(never)]
fn material_op(ctx: &mut HostCtx<'_>, op: u8) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let h = read_material_handle_arg(ctx, 1, &state.mts.keys);
    match op {
        0 => {
            // clone
            let Some(h) = h else {
                return Err(host_err("Material3D:clone invalid handle"));
            };
            let new_h = state
                .world
                .borrow_mut()
                .clone_material(h)
                .map_err(host_err)?;
            let t = make_material_handle_table(ctx, new_h, &state.mts.material_mt)
                .map_err(HostError::from)?;
            push_val(ctx, Value::Table(t))
        }
        1 => {
            // alive
            let alive = h.is_some_and(|h| state.world.borrow().material_alive(h));
            push_val(ctx, Value::Boolean(alive))
        }
        2 => {
            // destroy
            if let Some(h) = h {
                let mut w = state.world.borrow_mut();
                w.input_owned_materials.retain(|_, v| *v != h);
                w.destroy_material(h);
            }
            Ok(0)
        }
        3 => {
            // setAlphaMode
            let Some(h) = h else { return Ok(0) };
            let mode = ctx.with_string_arg(2, |b| match b {
                b"opaque" => Some(0),
                b"mask" => Some(1),
                b"blend" => Some(2),
                b"add" => Some(3),
                _ => None,
            });
            let mut w = state.world.borrow_mut();
            if w.material_alive(h) {
                w.materials[h.slot as usize].alpha_mode_override = mode.flatten();
                w.dirty_render = true;
            }
            Ok(0)
        }
        _ => {
            // setDoubleSided
            let Some(h) = h else { return Ok(0) };
            let ds = ctx.arg_bool(2);
            let mut w = state.world.borrow_mut();
            if w.material_alive(h) {
                w.materials[h.slot as usize].double_sided_override = ds;
                w.dirty_render = true;
            }
            Ok(0)
        }
    }
}

fn material_clone(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    material_op(ctx, 0)
}

#[cold]
#[inline(never)]
fn parse_material_uniform_fallback(
    ctx: &mut HostCtx<'_>,
    kind: nux_render_api::UniformFieldKind,
) -> Result<Option<ShaderUniformValue>, HostError> {
    let raw_val = ctx.value(3)?;
    let val = match kind {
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
            ShaderUniformValue::Color(pack_rgba_u32(c))
        }
        _ => return Ok(None),
    };
    Ok(Some(val))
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
                let b = ctx
                    .arg_bool(3)
                    .or_else(|| ctx.arg_f64(3).map(|n| n != 0.0))
                    .unwrap_or(false);
                ShaderUniformValue::Bool(b)
            }
            nux_render_api::UniformFieldKind::Vec2
            | nux_render_api::UniformFieldKind::Vec3
            | nux_render_api::UniformFieldKind::Vec4
            | nux_render_api::UniformFieldKind::Color => {
                let raw = match kind {
                    nux_render_api::UniformFieldKind::Vec2 => {
                        extract_vec3_arg_raw(ctx, 3, keys)
                            .map(|v| ShaderUniformValue::Vec2([v[0], v[1]]))
                    }
                    nux_render_api::UniformFieldKind::Vec3 => extract_vec3_arg_raw(ctx, 3, keys)
                        .or_else(|| {
                            extract_color_rgba_arg_raw(ctx, 3, keys).map(|c| [c[0], c[1], c[2]])
                        })
                        .map(ShaderUniformValue::Vec3),
                    nux_render_api::UniformFieldKind::Vec4 => {
                        extract_color_rgba_arg_raw(ctx, 3, keys).map(ShaderUniformValue::Vec4)
                    }
                    nux_render_api::UniformFieldKind::Color => {
                        extract_color_rgba_arg_raw(ctx, 3, keys)
                            .map(|c| ShaderUniformValue::Color(pack_rgba_u32(c)))
                    }
                    _ => None,
                };
                if let Some(v) = raw {
                    v
                } else if (kind == nux_render_api::UniformFieldKind::Vec2
                    && ctx.arg_table_has_metatable(3))
                    || (kind != nux_render_api::UniformFieldKind::Vec2 && ctx.arg_is_table(3))
                {
                    return Ok(SetOutcome::NeedFallback {
                        field: field.to_owned(),
                        kind,
                    });
                } else {
                    let msg = match kind {
                        nux_render_api::UniformFieldKind::Vec2 => "Material3D:set expected vec2",
                        nux_render_api::UniformFieldKind::Vec3 => {
                            "Material3D:set expected vector/vec3"
                        }
                        nux_render_api::UniformFieldKind::Vec4 => {
                            "Material3D:set expected color or vec4"
                        }
                        _ => "Material3D:set expected Color",
                    };
                    return Err(host_err(msg));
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
    if let SetOutcome::NeedFallback { field, kind } = outcome?
        && let Some(uniform_val) = parse_material_uniform_fallback(ctx, kind)?
    {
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
    let Some(h) = read_material_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    let Some(slot_name) = arg_string(ctx, 2) else {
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
    let parsed_arg = match ctx.value(3)? {
        Value::Nil => TexArg::Clear,
        Value::Table(t) => {
            let kind = tbl_get_opt_str(ctx, &t, "_kind");
            let path = tbl_get_opt_str(ctx, &t, "_path");
            let asset_id = tbl_get_f64(ctx, &t, "_asset_id")
                .filter(|v| v.is_finite() && *v >= 0.0 && *v < f64::from(u32::MAX))
                .map(|v| v as u32);
            if kind.as_deref() == Some("video") {
                let vid = tbl_get_f64(ctx, &t, "_video_id")
                    .filter(|v| v.is_finite() && *v >= 0.0 && *v < f64::from(u32::MAX))
                    .map(|v| VideoId(v as u32))
                    .filter(|v| v.is_some());
                let token = tbl_get_f64(ctx, &t, "_video_token")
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
        Value::String(s) => match s.to_str(ctx) {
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
    material_op(ctx, 3)
}
fn material_set_double_sided(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    material_op(ctx, 4)
}
fn material_eq(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    handle_eq_op(ctx, HANDLE_KIND_MATERIAL)
}
fn material_alive(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    material_op(ctx, 1)
}
fn material_destroy(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    material_op(ctx, 2)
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

#[inline(never)]
fn mesh_op(ctx: &mut HostCtx<'_>, op: u8) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let h = read_mesh_handle_arg(ctx, 1, keys);
    match op {
        0 => {
            // bounds
            let (min_v, max_v) = h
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
        1 | 2 => {
            // vertexCount / triangleCount
            let count = h.map_or(0.0, |h| {
                let w = state.world.borrow();
                if w.mesh_alive(h) {
                    let m = &w.meshes[h.slot as usize].mesh;
                    if op == 1 {
                        m.vertices.len() as f64
                    } else {
                        (m.indices.len() / 3) as f64
                    }
                } else {
                    0.0
                }
            });
            push_val(ctx, Value::Number(count))
        }
        3 => {
            // alive
            let alive = h.is_some_and(|h| state.world.borrow().mesh_alive(h));
            push_val(ctx, Value::Boolean(alive))
        }
        _ => {
            // destroy
            if let Some(h) = h {
                state.world.borrow_mut().destroy_mesh(h);
            }
            Ok(0)
        }
    }
}

fn mesh_bounds(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mesh_op(ctx, 0)
}
fn mesh_vertex_count(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mesh_op(ctx, 1)
}
fn mesh_triangle_count(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mesh_op(ctx, 2)
}
fn mesh_eq(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    handle_eq_op(ctx, HANDLE_KIND_MESH)
}
fn mesh_alive(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mesh_op(ctx, 3)
}
fn mesh_destroy(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mesh_op(ctx, 4)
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

#[inline(never)]
fn mark_entity_transform_dirty(w: &mut Scene3dWorld, i: usize) {
    w.dirty_world[i] = true;
    w.dirty_transforms = true;
    w.dirty_render = true;
}

#[inline(never)]
fn entity_op(ctx: &mut HostCtx<'_>, op: u8) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let h = read_entity_handle_arg(ctx, 1, keys);
    match op {
        0 => {
            // alive
            let alive = h.is_some_and(|h| state.world.borrow().entity_alive(h));
            push_val(ctx, Value::Boolean(alive))
        }
        1 => {
            // destroy
            if let Some(h) = h {
                state.world.borrow_mut().destroy_entity(h);
            }
            Ok(0)
        }
        2 => {
            // setParent
            let Some(child) = h else { return Ok(0) };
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
        3 => {
            // setPosition
            let Some(h) = h else { return Ok(0) };
            let Some(pos) = extract_vec3_or_xyz_args(ctx, 2, keys) else {
                return Ok(0);
            };
            let mut w = state.world.borrow_mut();
            if w.entity_alive(h) {
                let i = h.slot as usize;
                w.local_pos[i] = pos;
                mark_entity_transform_dirty(&mut w, i);
            }
            Ok(0)
        }
        4 | 9 | 11 => {
            // position / scale / worldPosition
            let default = if op == 9 { [1.0; 3] } else { [0.0; 3] };
            let v = h.map_or(default, |h| {
                if op == 11 {
                    let mut w = state.world.borrow_mut();
                    if w.entity_alive(h) {
                        w.update_world_transforms();
                        let m = w.world_matrix[h.slot as usize];
                        [m[12], m[13], m[14]]
                    } else {
                        default
                    }
                } else {
                    let w = state.world.borrow();
                    if w.entity_alive(h) {
                        let i = h.slot as usize;
                        if op == 4 {
                            w.local_pos[i]
                        } else {
                            w.local_scale[i]
                        }
                    } else {
                        default
                    }
                }
            });
            push_val(ctx, Value::Vector(v))
        }
        5 => {
            // setRotation
            let Some(h) = h else { return Ok(0) };
            let Some(q) = extract_quat_arg(ctx, 2, keys) else {
                return Ok(0);
            };
            let mut w = state.world.borrow_mut();
            if w.entity_alive(h) {
                let i = h.slot as usize;
                w.local_rot[i] = q;
                mark_entity_transform_dirty(&mut w, i);
            }
            Ok(0)
        }
        6 => {
            // rotation
            let q = h
                .and_then(|h| {
                    let w = state.world.borrow();
                    w.entity_alive(h).then(|| w.local_rot[h.slot as usize])
                })
                .unwrap_or(quat::IDENTITY);
            push_quat(ctx, q)?;
            Ok(1)
        }
        7 => {
            // setEuler
            let Some(h) = h else { return Ok(0) };
            let Some([rx, ry, rz]) = extract_vec3_or_xyz_args(ctx, 2, keys) else {
                return Ok(0);
            };
            let mut w = state.world.borrow_mut();
            if w.entity_alive(h) {
                let i = h.slot as usize;
                w.local_rot[i] = quat::from_euler_yxz(rx, ry, rz);
                mark_entity_transform_dirty(&mut w, i);
            }
            Ok(0)
        }
        8 => {
            // setScale
            let Some(h) = h else { return Ok(0) };
            let scale = if ctx.top() >= 4 {
                extract_vec3_or_xyz_args(ctx, 2, keys)
            } else {
                extract_scale_arg(ctx, 2, keys)
            };
            let Some(scale) = scale else { return Ok(0) };
            let mut w = state.world.borrow_mut();
            if w.entity_alive(h) {
                let i = h.slot as usize;
                w.local_scale[i] = scale;
                mark_entity_transform_dirty(&mut w, i);
            }
            Ok(0)
        }
        10 => {
            // lookAt
            let Some(h) = h else { return Ok(0) };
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
                mark_entity_transform_dirty(&mut w, i);
            }
            Ok(0)
        }
        12 => {
            // worldMatrix
            let m = h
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
        13 => {
            // worldBounds
            let (bmin, bmax) = h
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
        14..=16 => {
            // setVisible / setCastShadow / setReceiveShadow
            let Some(h) = h else { return Ok(0) };
            let v = ctx.arg_bool(2).unwrap_or(true);
            let mut w = state.world.borrow_mut();
            if w.entity_alive(h) {
                let slot = h.slot as usize;
                match op {
                    14 => w.visible[slot] = v,
                    15 => w.cast_shadow[slot] = v,
                    _ => w.receive_shadow[slot] = v,
                }
                w.dirty_render = true;
            }
            Ok(0)
        }
        17 => {
            // visible
            let vis = h.is_some_and(|h| {
                let w = state.world.borrow();
                w.entity_alive(h) && w.visible[h.slot as usize]
            });
            push_val(ctx, Value::Boolean(vis))
        }
        18 => {
            // setTag
            let Some(h) = h else { return Ok(0) };
            let tag = arg_string(ctx, 2).unwrap_or_default();
            state
                .world
                .borrow_mut()
                .set_entity_tag(h, tag)
                .map_err(host_err)?;
            Ok(0)
        }
        19 => {
            // tag
            let tag = h
                .map(|h| {
                    let w = state.world.borrow();
                    if w.entity_alive(h) {
                        w.tags[h.slot as usize].clone()
                    } else {
                        String::new()
                    }
                })
                .unwrap_or_default();
            let s = ctx.create_string(tag).map_err(HostError::from)?;
            push_val(ctx, Value::String(s))
        }
        20 => {
            // setLayerMask
            let Some(h) = h else { return Ok(0) };
            let mask = arg_f64_finite(ctx, 2).unwrap_or(1.0) as u32;
            let mut w = state.world.borrow_mut();
            if w.entity_alive(h) {
                w.layer_mask[h.slot as usize] = mask;
            }
            Ok(0)
        }
        21 => {
            // layerMask
            let mask = h.map_or(0.0, |h| {
                let w = state.world.borrow();
                if w.entity_alive(h) {
                    f64::from(w.layer_mask[h.slot as usize])
                } else {
                    0.0
                }
            });
            push_val(ctx, Value::Number(mask))
        }
        22 => {
            // setCollider
            let Some(h) = h else { return Ok(0) };
            let kind = ctx
                .with_string_arg(2, |b| match b {
                    b"none" => ColliderKind::None,
                    b"sphere" => ColliderKind::Sphere,
                    b"mesh" => ColliderKind::Mesh,
                    _ => ColliderKind::Aabb,
                })
                .unwrap_or(ColliderKind::Aabb);
            let mut w = state.world.borrow_mut();
            if w.entity_alive(h) {
                w.collider[h.slot as usize] = kind;
            }
            Ok(0)
        }
        23 => {
            // setTint
            let Some(h) = h else { return Ok(0) };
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
        24 => {
            // stopClip
            let Some(h) = h else { return Ok(0) };
            let mut w = state.world.borrow_mut();
            if w.entity_alive(h)
                && let Some(anim) = w.anim_state[h.slot as usize].as_mut()
            {
                anim.playing = false;
                if let Some(cf) = anim.crossfade.as_mut() {
                    cf.paused = true;
                    if let CrossfadeFrom::Clip { playing, .. } = &mut cf.from {
                        *playing = false;
                    }
                }
                w.dirty_render = true;
            }
            Ok(0)
        }
        25 | 26 => {
            // setClipTime / setClipSpeed
            let Some(h) = h else { return Ok(0) };
            let Some(val) = arg_f32(ctx, 2) else {
                return Ok(0);
            };
            let mut w = state.world.borrow_mut();
            if w.entity_alive(h) {
                let i = h.slot as usize;
                if op == 25 {
                    w.clear_entity_crossfade(i);
                    let anim = w.anim_state[i].get_or_insert_with(EntityAnimState::default);
                    anim.time = val.max(0.0);
                    w.anim_bounds_dirty[i] = true;
                    mark_entity_transform_dirty(&mut w, i);
                } else {
                    let anim = w.anim_state[i].get_or_insert_with(EntityAnimState::default);
                    anim.speed = val;
                }
            }
            Ok(0)
        }
        _ => {
            // 27: setBoneRotation, 28: setBoneEuler
            let Some(h) = h else { return Ok(0) };
            let Some(bone) = parse_bone_query_arg(ctx, 2) else {
                return Ok(0);
            };
            let (q, opts_idx) = if op == 27 {
                (extract_quat_arg(ctx, 3, keys), 4isize)
            } else if ctx.arg_f64(3).is_some() {
                let euler = match (arg_f32(ctx, 3), arg_f32(ctx, 4), arg_f32(ctx, 5)) {
                    (Some(rx), Some(ry), Some(rz)) => Some(quat::from_euler_yxz(rx, ry, rz)),
                    _ => None,
                };
                (euler, 6isize)
            } else {
                (
                    extract_vec3_arg(ctx, 3, keys)
                        .map(|[rx, ry, rz]| quat::from_euler_yxz(rx, ry, rz)),
                    4isize,
                )
            };
            let Some(q) = q else { return Ok(0) };
            let Some((mode, weight)) = parse_bone_override_opts(ctx, opts_idx) else {
                return Ok(0);
            };
            let mut w = state.world.borrow_mut();
            match &bone {
                ParsedBoneQuery::Name(name) => {
                    w.set_bone_override(h, BoneQuery::Name(name), q, mode, weight);
                }
                ParsedBoneQuery::Index(idx) => {
                    w.set_bone_override(h, BoneQuery::Index(*idx), q, mode, weight);
                }
            }
            Ok(0)
        }
    }
}

fn entity_eq(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    handle_eq_op(ctx, HANDLE_KIND_ENTITY)
}
fn entity_alive(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 0)
}
fn entity_destroy(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 1)
}
fn entity_set_parent(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 2)
}
fn entity_set_position(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 3)
}
fn entity_position(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 4)
}
fn entity_set_rotation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 5)
}
fn entity_rotation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 6)
}
fn entity_set_euler(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 7)
}
fn entity_set_scale(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 8)
}
fn entity_scale(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 9)
}
fn entity_look_at(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 10)
}
fn entity_world_position(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 11)
}
fn entity_world_matrix(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 12)
}
fn entity_world_bounds(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 13)
}
fn entity_set_visible(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 14)
}
fn entity_set_cast_shadow(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 15)
}
fn entity_set_receive_shadow(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 16)
}
fn entity_visible(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 17)
}
fn entity_set_tag(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 18)
}
fn entity_tag(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 19)
}
fn entity_set_layer_mask(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 20)
}
fn entity_layer_mask(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 21)
}
fn entity_set_collider(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 22)
}

fn entity_set_material(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(h) = read_entity_handle_arg(ctx, 1, keys) else {
        return Ok(0);
    };
    let mh = if ctx.arg_is_nil(2) {
        None
    } else {
        read_material_handle_arg(ctx, 2, keys)
    };
    let slot_idx_opt = arg_non_neg_usize(ctx, 3);
    let slot_is_nil = ctx.arg_is_nil(3);
    let slot_name_opt = if slot_idx_opt.is_none() && !slot_is_nil {
        arg_string(ctx, 3)
    } else {
        None
    };
    let mut w = state.world.borrow_mut();
    if !w.entity_alive(h) {
        return Ok(0);
    }
    let i = h.slot as usize;
    const MAX_ENTITY_SLOT_OVERRIDES: usize = 64;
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
    } else if slot_is_nil {
        w.default_material[i] = mh;
    } else if let Some(slot_name) = slot_name_opt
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
        if let Some((Some(old_idx), old_m)) = w.named_slot_materials[i].remove(&slot_name)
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
    w.material_binding_revision = w.material_binding_revision.wrapping_add(1);
    w.dirty_render = true;
    Ok(0)
}

fn entity_set_tint(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 23)
}

fn entity_play_clip(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_entity_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    let clip_name = arg_string(ctx, 2).unwrap_or_default();
    let mut looping = true;
    let mut speed = 1.0f32;
    let mut start_time = 0.0f32;
    if let Some(opts) = arg_opt_table(ctx, 3) {
        if let Some(b) = tbl_get_opt_bool(ctx, &opts, "loop") {
            looping = b;
        }
        if let Some(f) = tbl_get_opt_f32(ctx, &opts, "speed") {
            speed = f;
        }
        if let Some(f) = tbl_get_opt_f32(ctx, &opts, "time") {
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
    w.clear_entity_crossfade(i);
    let existing = w.anim_state[i].get_or_insert_with(EntityAnimState::default);
    existing.clip_selector = Some(OwnedClipSelector::Name(clip_name));
    existing.clip_index = clip_index;
    existing.time = start_time;
    existing.speed = speed;
    existing.looping = looping;
    existing.playing = clip_index.is_some();
    w.dirty_world[i] = true;
    w.anim_bounds_dirty[i] = true;
    w.dirty_transforms = true;
    w.dirty_render = true;
    Ok(0)
}

fn entity_crossfade_clip(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_entity_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    enum ParsedClip {
        Name(String),
        Index(usize),
    }
    let clip = if let Some(idx) = arg_non_neg_exact_index(ctx, 2) {
        ParsedClip::Index(idx)
    } else if ctx.arg_is_nil(2) {
        ParsedClip::Name(String::new())
    } else if let Some(name) = arg_string(ctx, 2) {
        ParsedClip::Name(name)
    } else {
        return Ok(0);
    };
    let duration = arg_f32(ctx, 3).unwrap_or(0.0);
    let mut opts = CrossfadeClipOptions::default();
    if let Some(tbl) = arg_opt_table(ctx, 4) {
        if let Some(b) = tbl_get_opt_bool(ctx, &tbl, "loop") {
            opts.looping = b;
        }
        if let Some(f) = tbl_get_opt_f32(ctx, &tbl, "speed") {
            opts.speed = f;
        }
        if let Some(f) = tbl_get_opt_f32(ctx, &tbl, "time") {
            opts.start_time = f.max(0.0);
        }
        if let Some(ease_name) = tbl_get_opt_str(ctx, &tbl, "easing")
            && let Some(easing) = CrossfadeEasing::from_str_opt(&ease_name)
        {
            opts.easing = easing;
        }
    }
    let mut w = state.world.borrow_mut();
    match &clip {
        ParsedClip::Name(name) => w.crossfade_clip(h, ClipSelector::Name(name), duration, opts),
        ParsedClip::Index(idx) => w.crossfade_clip(h, ClipSelector::Index(*idx), duration, opts),
    }
    Ok(0)
}

fn entity_stop_clip(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 24)
}
fn entity_set_clip_time(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 25)
}
fn entity_set_clip_speed(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 26)
}

fn entity_clip_duration(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_entity_handle_arg(ctx, 1, &state.mts.keys) else {
        return push_val(ctx, Value::Number(0.0));
    };
    let clip_name = arg_string(ctx, 2);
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
    push_val(ctx, Value::Number(f64::from(dur)))
}

const MAX_SCENE3D_MORPH_NAME_BYTES: usize = 256;

fn entity_set_morph_weight(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_entity_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    let Some(weight) = arg_f32(ctx, 3) else {
        return Ok(0);
    };
    let arg1_idx = arg_non_neg_usize(ctx, 2);
    let arg1_name = if arg1_idx.is_none() {
        arg_string(ctx, 2)
    } else {
        None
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
        if name.is_empty() || name.len() > MAX_SCENE3D_MORPH_NAME_BYTES {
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

fn entity_clear_morph_weight(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_entity_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    if ctx.top() < 2 || ctx.arg_is_nil(2) {
        state.world.borrow_mut().clear_morph_weight(h, None);
        return Ok(0);
    }
    if let Some(idx) = arg_non_neg_exact_index(ctx, 2) {
        state
            .world
            .borrow_mut()
            .clear_morph_weight(h, Some(MorphClearTarget::Index(idx)));
        return Ok(0);
    }
    if let Some(name) = arg_string(ctx, 2) {
        state
            .world
            .borrow_mut()
            .clear_morph_weight(h, Some(MorphClearTarget::Name(&name)));
    }
    Ok(0)
}

fn entity_set_bone_rotation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 27)
}
fn entity_set_bone_euler(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    entity_op(ctx, 28)
}

fn entity_clear_bone_override(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_entity_handle_arg(ctx, 1, &state.mts.keys) else {
        return Ok(0);
    };
    if ctx.top() < 2 || ctx.arg_is_nil(2) {
        state.world.borrow_mut().clear_bone_override(h, None);
        return Ok(0);
    }
    let Some(bone) = parse_bone_query_arg(ctx, 2) else {
        return Ok(0);
    };
    let mut w = state.world.borrow_mut();
    match &bone {
        ParsedBoneQuery::Name(name) => w.clear_bone_override(h, Some(BoneQuery::Name(name))),
        ParsedBoneQuery::Index(idx) => w.clear_bone_override(h, Some(BoneQuery::Index(*idx))),
    }
    Ok(0)
}

fn entity_bone_world_position(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(h) = read_entity_handle_arg(ctx, 1, &state.mts.keys) else {
        return push_val(ctx, Value::Nil);
    };
    let Some(bone) = parse_bone_query_arg(ctx, 2) else {
        return push_val(ctx, Value::Nil);
    };
    let res = {
        let mut w = state.world.borrow_mut();
        match &bone {
            ParsedBoneQuery::Name(name) => w.bone_world_transform(h, BoneQuery::Name(name)),
            ParsedBoneQuery::Index(idx) => w.bone_world_transform(h, BoneQuery::Index(*idx)),
        }
    };
    match res {
        Some((pos, _)) => push_val(ctx, Value::Vector(pos)),
        None => push_val(ctx, Value::Nil),
    }
}

fn entity_bone_world_rotation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(h) = read_entity_handle_arg(ctx, 1, keys) else {
        return push_val(ctx, Value::Nil);
    };
    let Some(bone) = parse_bone_query_arg(ctx, 2) else {
        return push_val(ctx, Value::Nil);
    };
    let res = {
        let mut w = state.world.borrow_mut();
        match &bone {
            ParsedBoneQuery::Name(name) => w.bone_world_transform(h, BoneQuery::Name(name)),
            ParsedBoneQuery::Index(idx) => w.bone_world_transform(h, BoneQuery::Index(*idx)),
        }
    };
    match res {
        Some((_, rot)) => {
            push_quat(ctx, rot)?;
            Ok(1)
        }
        None => push_val(ctx, Value::Nil),
    }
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
    (
        "crossfadeClip",
        "Entity3D.crossfadeClip",
        entity_crossfade_clip,
    ),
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
        "clearMorphWeight",
        "Entity3D.clearMorphWeight",
        entity_clear_morph_weight,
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
    (
        "boneWorldPosition",
        "Entity3D.boneWorldPosition",
        entity_bone_world_position,
    ),
    (
        "boneWorldRotation",
        "Entity3D.boneWorldRotation",
        entity_bone_world_rotation,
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
    set_init_val(vm, &methods, "setLayerMask", Value::Function(set_layer_fn.clone()))?;
    set_init_val(vm, &methods, "setLayer", Value::Function(set_layer_fn))?;
    set_init_val(vm, &methods, "layerMask", Value::Function(get_layer_fn.clone()))?;
    set_init_val(vm, &methods, "layer", Value::Function(get_layer_fn))?;

    let eq_fn = vm
        .create_fn("Entity3D.__eq", entity_eq)
        .map_err(vm_init_err)?;
    set_init_val(vm, &mt, "__index", Value::Table(methods))?;
    set_init_val(vm, &mt, "__eq", Value::Function(eq_fn))?;
    Ok(mt)
}

enum ParsedBoneQuery {
    Name(String),
    Index(usize),
}

#[inline(never)]
fn arg_non_neg_exact_index(ctx: &HostCtx<'_>, i: isize) -> Option<usize> {
    if let Some(n) = ctx.arg_i64(i) {
        return u32::try_from(n)
            .ok()
            .and_then(|v| usize::try_from(v).ok());
    }
    arg_f64_finite(ctx, i)
        .filter(|&n| n >= 0.0 && n.fract() == 0.0 && n <= f64::from(u32::MAX))
        .and_then(|n| usize::try_from(n as u32).ok())
}

#[inline(never)]
fn parse_bone_query_arg(ctx: &HostCtx<'_>, i: isize) -> Option<ParsedBoneQuery> {
    if let Some(idx) = arg_non_neg_exact_index(ctx, i) {
        return Some(ParsedBoneQuery::Index(idx));
    }
    arg_string(ctx, i).map(ParsedBoneQuery::Name)
}

#[inline(never)]
fn parse_bone_override_opts(
    ctx: &mut HostCtx<'_>,
    opts_idx: isize,
) -> Option<(nux_model3d::BoneOverrideMode, f32)> {
    if (ctx.top() as isize) < opts_idx || ctx.arg_is_nil(opts_idx) {
        return Some((nux_model3d::BoneOverrideMode::Replace, 1.0));
    }
    let opts = arg_opt_table(ctx, opts_idx)?;
    let additive = tbl_get_opt_bool(ctx, &opts, "additive").unwrap_or(false);
    let weight = match tbl_get_val(ctx, &opts, "weight") {
        None | Some(Value::Nil) => 1.0,
        Some(v) => val_f32(Some(&v))?.clamp(0.0, 1.0),
    };
    let mode = if additive {
        nux_model3d::BoneOverrideMode::Additive
    } else {
        nux_model3d::BoneOverrideMode::Replace
    };
    Some((mode, weight))
}

#[inline(never)]
fn read_batch_and_index(
    ctx: &mut HostCtx<'_>,
    keys: &Scene3dKeys,
    method: &str,
) -> Result<Option<(Batch3dHandle, usize)>, HostError> {
    let Some(h) = read_batch_handle_arg(ctx, 1, keys) else {
        return Ok(None);
    };
    let Some(idx_f) = arg_f64_finite(ctx, 2) else {
        return Err(host_err(format!("InstanceBatch3D:{method} invalid index")));
    };
    if idx_f < 0.0 {
        return Err(host_err(format!(
            "InstanceBatch3D:{method} index out of bounds"
        )));
    }
    Ok(Some((h, idx_f as usize)))
}

#[inline(never)]
fn batch_op(ctx: &mut HostCtx<'_>, op: u8) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    match op {
        0 => {
            // setCount
            let Some(h) = read_batch_handle_arg(ctx, 1, keys) else {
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
        1 | 2 => {
            // count / maxCount
            let max = op == 2;
            let count = read_batch_handle_arg(ctx, 1, keys).map_or(0.0, |h| {
                let w = state.world.borrow();
                if w.batch_alive(h) {
                    let b = &w.batches[h.slot as usize];
                    if max {
                        b.max_count as f64
                    } else {
                        b.active_count as f64
                    }
                } else {
                    0.0
                }
            });
            push_val(ctx, Value::Number(count))
        }
        3 => {
            // setTransform
            let Some((h, idx)) = read_batch_and_index(ctx, keys, "setTransform")? else {
                return Ok(0);
            };
            let pos = extract_vec3_arg(ctx, 3, keys)
                .ok_or_else(|| host_err("InstanceBatch3D:setTransform expected finite pos"))?;
            let rot = if ctx.top() < 4 || ctx.arg_is_nil(4) {
                quat::IDENTITY
            } else {
                extract_quat_arg(ctx, 4, keys)
                    .or_else(|| {
                        extract_vec3_arg(ctx, 4, keys)
                            .map(|[rx, ry, rz]| quat::from_euler_yxz(rx, ry, rz))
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
        4 => {
            // setMatrix
            let Some((h, idx)) = read_batch_and_index(ctx, keys, "setMatrix")? else {
                return Ok(0);
            };
            let m = extract_mat4_arg(ctx, 3)
                .ok_or_else(|| host_err("InstanceBatch3D:setMatrix expected finite Mat4"))?;
            let mut w = state.world.borrow_mut();
            if w.batch_alive(h) {
                w.batches[h.slot as usize]
                    .write_matrix(idx, &m)
                    .map_err(host_err)?;
                w.dirty_render = true;
            }
            Ok(0)
        }
        5 => {
            // setColor
            let Some((h, idx)) = read_batch_and_index(ctx, keys, "setColor")? else {
                return Ok(0);
            };
            let rgba = extract_color_linear_rgba_arg(ctx, 3, keys)
                .ok_or_else(|| host_err("InstanceBatch3D:setColor expected Color"))?;
            let mut w = state.world.borrow_mut();
            if w.batch_alive(h) {
                w.batches[h.slot as usize]
                    .write_color(idx, rgba)
                    .map_err(host_err)?;
                w.dirty_render = true;
            }
            Ok(0)
        }
        6 => {
            // setCustom
            let Some((h, idx)) = read_batch_and_index(ctx, keys, "setCustom")? else {
                return Ok(0);
            };
            let x = arg_f32(ctx, 3).unwrap_or(0.0);
            let y = arg_f32(ctx, 4).unwrap_or(0.0);
            let z = arg_f32(ctx, 5).unwrap_or(0.0);
            let w_val = arg_f32(ctx, 6).unwrap_or(0.0);
            let mut w = state.world.borrow_mut();
            if w.batch_alive(h) {
                w.batches[h.slot as usize]
                    .write_custom(idx, [x, y, z, w_val])
                    .map_err(host_err)?;
                w.dirty_render = true;
            }
            Ok(0)
        }
        7 => {
            // setMaterial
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
                w.material_binding_revision = w.material_binding_revision.wrapping_add(1);
                w.dirty_render = true;
            }
            Ok(0)
        }
        8 | 9 => {
            // setVisible / setCastShadow
            let Some(h) = read_batch_handle_arg(ctx, 1, keys) else {
                return Ok(0);
            };
            let val = ctx.arg_bool(2).unwrap_or(true);
            let mut w = state.world.borrow_mut();
            if w.batch_alive(h) {
                let b = &mut w.batches[h.slot as usize];
                if op == 9 {
                    b.cast_shadow = val;
                } else {
                    b.visible = val;
                }
                w.dirty_render = true;
            }
            Ok(0)
        }
        _ => {
            // destroy
            if let Some(h) = read_batch_handle_arg(ctx, 1, keys) {
                state.world.borrow_mut().destroy_batch(h);
            }
            Ok(0)
        }
    }
}

fn batch_set_count(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    batch_op(ctx, 0)
}
fn batch_count(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    batch_op(ctx, 1)
}
fn batch_max_count(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    batch_op(ctx, 2)
}
fn batch_set_transform(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    batch_op(ctx, 3)
}
fn batch_set_matrix(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    batch_op(ctx, 4)
}
fn batch_set_color(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    batch_op(ctx, 5)
}
fn batch_set_custom(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    batch_op(ctx, 6)
}
fn batch_set_material(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    batch_op(ctx, 7)
}
fn batch_set_visible(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    batch_op(ctx, 8)
}
fn batch_set_cast_shadow(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    batch_op(ctx, 9)
}
fn batch_destroy(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    batch_op(ctx, 10)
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

#[inline(never)]
fn light_op(ctx: &mut HostCtx<'_>, op: u8) -> Result<usize, HostError> {
    enum LightMut {
        Position([f32; 3]),
        Direction([f32; 3]),
        Color([f32; 3]),
        Intensity(f32),
        Range(f32),
        Angles(f32, f32),
        CastShadow(bool),
        Enabled(bool),
    }

    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    let Some(h) = read_light_handle_arg(ctx, 1, keys) else {
        return Ok(0);
    };
    if op == 8 {
        state.world.borrow_mut().destroy_light(h);
        return Ok(0);
    }
    let change = match op {
        0 => {
            let Some(p) = extract_vec3_arg(ctx, 2, keys) else {
                return Ok(0);
            };
            LightMut::Position(p)
        }
        1 => {
            let Some(d) = extract_vec3_arg(ctx, 2, keys) else {
                return Ok(0);
            };
            LightMut::Direction(d)
        }
        2 => {
            let v = ctx.value(2)?;
            let Some(rgb) = extract_color_linear_rgb(ctx, &v) else {
                return Ok(0);
            };
            LightMut::Color(rgb)
        }
        3 => {
            let Some(v) = arg_f32(ctx, 2) else {
                return Ok(0);
            };
            LightMut::Intensity(v.max(0.0))
        }
        4 => {
            let Some(v) = arg_f32(ctx, 2) else {
                return Ok(0);
            };
            LightMut::Range(v.max(0.01))
        }
        5 => {
            let inner = arg_f32(ctx, 2).unwrap_or(20.0).clamp(0.1, 89.0);
            let outer = arg_f32(ctx, 3).unwrap_or(35.0).clamp(inner, 89.5);
            LightMut::Angles(inner, outer)
        }
        6 => LightMut::CastShadow(ctx.arg_bool(2).unwrap_or(false)),
        _ => LightMut::Enabled(ctx.arg_bool(2).unwrap_or(true)),
    };
    let mut w = state.world.borrow_mut();
    if w.light_alive(h) {
        let l = &mut w.lights[h.slot as usize];
        match change {
            LightMut::Position(p) => l.position = p,
            LightMut::Direction(d) => l.direction = d,
            LightMut::Color(rgb) => l.color = rgb,
            LightMut::Intensity(v) => l.intensity = v,
            LightMut::Range(v) => l.range = v,
            LightMut::Angles(inner, outer) => {
                l.inner_angle_deg = inner;
                l.outer_angle_deg = outer;
            }
            LightMut::CastShadow(v) => l.cast_shadow = v,
            LightMut::Enabled(v) => l.enabled = v,
        }
        w.dirty_render = true;
    }
    Ok(0)
}

fn light_set_position(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    light_op(ctx, 0)
}
fn light_set_direction(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    light_op(ctx, 1)
}
fn light_set_color(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    light_op(ctx, 2)
}
fn light_set_intensity(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    light_op(ctx, 3)
}
fn light_set_range(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    light_op(ctx, 4)
}
fn light_set_angles(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    light_op(ctx, 5)
}
fn light_set_cast_shadow(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    light_op(ctx, 6)
}
fn light_set_enabled(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    light_op(ctx, 7)
}
fn light_destroy(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    light_op(ctx, 8)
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

#[inline(never)]
fn read_model_asset_id(ctx: &mut HostCtx<'_>) -> Option<u32> {
    let t = arg_opt_table(ctx, 1)?;
    tbl_get_f64(ctx, &t, "_asset_id").map(|v| v as u32)
}

#[inline(never)]
fn push_string_list(ctx: &mut HostCtx<'_>, names: Vec<String>) -> Result<usize, HostError> {
    let out = ctx.create_table().map_err(HostError::from)?;
    for (i, name) in names.into_iter().enumerate() {
        out.set(ctx, (i + 1) as i64, name.as_str())
            .map_err(HostError::from)?;
    }
    push_val(ctx, Value::Table(out))
}

#[inline(never)]
fn model_asset_op(ctx: &mut HostCtx<'_>, op: u8) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let aid = read_model_asset_id(ctx);
    match op {
        0 | 1 | 4 => {
            let names = aid
                .and_then(|aid| {
                    let w = state.world.borrow();
                    let reg = w.registry.borrow();
                    reg.models_by_id.get(&aid).map(|a| match op {
                        0 => a
                            .model
                            .animations
                            .iter()
                            .enumerate()
                            .map(|(i, c)| c.name.clone().unwrap_or_else(|| format!("clip_{i}")))
                            .collect(),
                        1 => a.model.bone_names(),
                        _ => a
                            .model
                            .morph_target_names()
                            .into_iter()
                            .filter(|n| n.len() <= MAX_SCENE3D_MORPH_NAME_BYTES)
                            .collect(),
                    })
                })
                .unwrap_or_default();
            push_string_list(ctx, names)
        }
        2 => {
            let count = aid
                .and_then(|aid| {
                    let w = state.world.borrow();
                    let reg = w.registry.borrow();
                    reg.models_by_id.get(&aid).and_then(|a| {
                        a.model
                            .morph_target_counts()
                            .into_iter()
                            .map(|(_, c)| c)
                            .max()
                    })
                })
                .unwrap_or(0);
            push_val(ctx, Value::Number(count as f64))
        }
        _ => {
            let (bmin, bmax) = aid
                .and_then(|id| {
                    let w = state.world.borrow();
                    let reg = w.registry.borrow();
                    reg.models_by_id
                        .get(&id)
                        .map(|a| (a.model.bounds.min, a.model.bounds.max))
                })
                .unwrap_or(([0.0; 3], [0.0; 3]));
            push_bounds(ctx, bmin, bmax, &state.mts.keys)?;
            Ok(1)
        }
    }
}

fn model_asset_clips(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    model_asset_op(ctx, 0)
}
fn model_asset_bones(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    model_asset_op(ctx, 1)
}
fn model_asset_morph_count(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    model_asset_op(ctx, 2)
}
fn model_asset_bounds(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    model_asset_op(ctx, 3)
}
fn model_asset_morph_names(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    model_asset_op(ctx, 4)
}

const MODEL_ASSET_METHODS: &[(&str, &str, NativeHostFn)] = &[
    ("clips", "ModelAsset3D.clips", model_asset_clips),
    ("bones", "ModelAsset3D.bones", model_asset_bones),
    (
        "morphCount",
        "ModelAsset3D.morphCount",
        model_asset_morph_count,
    ),
    (
        "morphNames",
        "ModelAsset3D.morphNames",
        model_asset_morph_names,
    ),
    ("bounds", "ModelAsset3D.bounds", model_asset_bounds),
];

fn build_model_asset_metatable(vm: &mut Vm) -> Result<Table, ScriptError> {
    make_methods_metatable(vm, MODEL_ASSET_METHODS, None)
}

#[inline(never)]
fn audio_op(ctx: &mut HostCtx<'_>, stop: bool) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(t) = arg_opt_table(ctx, 1) else {
        return Ok(0);
    };
    let Some(path) = tbl_get_opt_str(ctx, &t, "_path") else {
        return Ok(0);
    };
    let mut volume = if stop { 0.0f32 } else { 1.0f32 };
    let mut pitch = 1.0f32;
    let mut looping = false;
    if !stop
        && let Some(opts) = arg_opt_table(ctx, 2)
    {
        if let Some(f) = tbl_get_opt_f32(ctx, &opts, "volume") {
            volume = f.clamp(0.0, 2.0);
        }
        if let Some(f) = tbl_get_opt_f32(ctx, &opts, "pitch") {
            pitch = f.clamp(0.1, 4.0);
        }
        if let Some(b) = tbl_get_opt_bool(ctx, &opts, "loop") {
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
        stop,
        volume,
        pitch,
        looping,
    })
    .map_err(host_err)?;
    Ok(0)
}

fn audio_play(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    audio_op(ctx, false)
}

fn audio_stop(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    audio_op(ctx, true)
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

#[inline(never)]
fn camera_op(ctx: &mut HostCtx<'_>, op: u8) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let keys = &state.mts.keys;
    match op {
        0 | 1 => {
            // perspective / ortho
            let near = arg_f32(ctx, 3).unwrap_or(0.05).max(1e-4);
            let far = arg_f32(ctx, 4).unwrap_or(200.0).max(near + 0.01);
            let proj = if op == 0 {
                CameraProjection::Perspective {
                    fov_deg: arg_f32(ctx, 2).unwrap_or(40.0).clamp(1.0, 175.0),
                    near,
                    far,
                }
            } else {
                CameraProjection::Ortho {
                    height: arg_f32(ctx, 2).unwrap_or(10.0).max(1e-3),
                    near,
                    far,
                }
            };
            let mut w = state.world.borrow_mut();
            w.camera.projection = proj;
            w.dirty_render = true;
            Ok(0)
        }
        2 => {
            // setPosition
            if let Some(pos) = extract_vec3_or_xyz_args(ctx, 2, keys) {
                let mut w = state.world.borrow_mut();
                w.camera.position = pos;
                w.dirty_render = true;
            }
            Ok(0)
        }
        3 => {
            // position
            let pos = state.world.borrow().camera.position;
            push_val(ctx, Value::Vector(pos))
        }
        4 => {
            // setRotation
            if let Some(q) = extract_quat_arg(ctx, 2, keys) {
                let mut w = state.world.borrow_mut();
                w.camera.rotation = q;
                w.dirty_render = true;
            }
            Ok(0)
        }
        5 => {
            // rotation
            let q = state.world.borrow().camera.rotation;
            push_quat(ctx, q)?;
            Ok(1)
        }
        6 => {
            // lookAt
            if let Some(target) = extract_vec3_arg(ctx, 2, keys) {
                let up = extract_vec3_arg(ctx, 3, keys).unwrap_or([0.0, 1.0, 0.0]);
                let mut w = state.world.borrow_mut();
                let pos = w.camera.position;
                let fwd = [target[0] - pos[0], target[1] - pos[1], target[2] - pos[2]];
                w.camera.rotation = quat::look_rotation(fwd, up);
                w.dirty_render = true;
            }
            Ok(0)
        }
        7 => {
            // screenToRay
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
            ctx.push_table_fields(
                &[
                    (keys.origin(), Value::Vector(origin)),
                    (keys.dir(), Value::Vector(dir)),
                ],
                None,
            )?;
            Ok(1)
        }
        _ => {
            // worldToScreen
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
                    (keys.x(), Value::Number(f64::from(sx))),
                    (keys.y(), Value::Number(f64::from(sy))),
                    (keys.depth(), Value::Number(f64::from(depth))),
                    (keys.visible(), Value::Boolean(visible)),
                ],
                None,
            )?;
            Ok(1)
        }
    }
}

fn camera_perspective(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    camera_op(ctx, 0)
}
fn camera_ortho(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    camera_op(ctx, 1)
}
fn camera_set_position(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    camera_op(ctx, 2)
}
fn camera_position(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    camera_op(ctx, 3)
}
fn camera_set_rotation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    camera_op(ctx, 4)
}
fn camera_rotation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    camera_op(ctx, 5)
}
fn camera_look_at(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    camera_op(ctx, 6)
}
fn camera_screen_to_ray(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    camera_op(ctx, 7)
}
fn camera_world_to_screen(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    camera_op(ctx, 8)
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

#[inline(never)]
fn scene_op(ctx: &mut HostCtx<'_>, op: u8) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    match op {
        0 => {
            // model
            let Some(path) = arg_string(ctx, 2) else {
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
            push_val(ctx, Value::Table(t))
        }
        1 => {
            // material
            let Some(path) = arg_string(ctx, 2) else {
                return Err(host_err("scene:material expected shader path string"));
            };
            let asset_ref = crate::script::ScriptAssetRef::Name(path);
            let h = state
                .world
                .borrow_mut()
                .create_material(&asset_ref)
                .map_err(host_err)?;
            let t = make_material_handle_table(ctx, h, &state.mts.material_mt)
                .map_err(HostError::from)?;
            push_val(ctx, Value::Table(t))
        }
        2 => {
            // image
            let Some(path) = arg_string(ctx, 2) else {
                return Err(host_err("scene:image expected asset path string"));
            };
            let t =
                make_image_asset_table(ctx, "image", None, &path, None, &state.mts.image_asset_mt)
                    .map_err(HostError::from)?;
            push_val(ctx, Value::Table(t))
        }
        3 => {
            // audio
            let Some(path) = arg_string(ctx, 2) else {
                return Err(host_err("scene:audio expected asset path string"));
            };
            let t =
                make_audio_clip_table(ctx, &path, &state.mts.audio_mt).map_err(HostError::from)?;
            push_val(ctx, Value::Table(t))
        }
        4 => {
            // setEnvironment
            let preset = ctx
                .with_string_arg(2, |b| match b {
                    b"warm" => Model3dEnvironmentPreset::Warm,
                    b"cool" => Model3dEnvironmentPreset::Cool,
                    b"dark" => Model3dEnvironmentPreset::Dark,
                    b"sunset" => Model3dEnvironmentPreset::Sunset,
                    b"neon" => Model3dEnvironmentPreset::Neon,
                    _ => Model3dEnvironmentPreset::Studio,
                })
                .unwrap_or(Model3dEnvironmentPreset::Studio);
            let mut w = state.world.borrow_mut();
            w.environment = preset;
            w.dirty_render = true;
            Ok(0)
        }
        5 => {
            // setExposure
            if let Some(v) = arg_f32(ctx, 2) {
                let mut w = state.world.borrow_mut();
                w.exposure = v.clamp(0.05, 8.0);
                w.dirty_render = true;
            }
            Ok(0)
        }
        6 => {
            // setToneMapping
            let mode = ctx
                .with_string_arg(2, |b| match b {
                    b"aces" => Model3dToneMapping::Aces,
                    b"linear" => Model3dToneMapping::Linear,
                    _ => Model3dToneMapping::AgX,
                })
                .unwrap_or(Model3dToneMapping::AgX);
            let mut w = state.world.borrow_mut();
            w.tone_mapping = mode;
            w.dirty_render = true;
            Ok(0)
        }
        7 => {
            // setBackground
            let bg = if ctx.arg_is_nil(2) {
                None
            } else {
                extract_color_rgba_arg(ctx, 2, &state.mts.keys)
            };
            let mut w = state.world.borrow_mut();
            w.background = bg;
            w.dirty_render = true;
            Ok(0)
        }
        8 => {
            // setShadows
            let mode = ctx
                .with_string_arg(2, |b| match b {
                    b"contact" => Scene3dShadowMode::Contact,
                    b"directional" => Scene3dShadowMode::Directional,
                    _ => Scene3dShadowMode::None,
                })
                .unwrap_or(Scene3dShadowMode::None);
            let mut w = state.world.borrow_mut();
            w.shadow_mode = mode;
            w.dirty_render = true;
            Ok(0)
        }
        9 => {
            // stopHaptics
            state
                .world
                .borrow_mut()
                .queue_haptic(crate::haptic::ScriptHapticRequest::Stop);
            Ok(0)
        }
        10 => {
            // raycast
            let hit = parse_raycast_args(ctx, &state.mts.keys).and_then(
                |(origin, dir, max_dist, mask)| {
                    state
                        .world
                        .borrow_mut()
                        .raycast_all(origin, dir, max_dist, mask)
                        .into_iter()
                        .next()
                },
            );
            let t = make_raycast_hit_table(ctx, hit, &state.mts.entity_mt)?;
            push_val(ctx, Value::Table(t))
        }
        11 => {
            // raycastAll
            let out = ctx.create_table().map_err(HostError::from)?;
            if let Some((origin, dir, max_dist, mask)) = parse_raycast_args(ctx, &state.mts.keys) {
                let hits = state
                    .world
                    .borrow_mut()
                    .raycast_all(origin, dir, max_dist, mask);
                for (i, h) in hits.into_iter().enumerate() {
                    let row = make_raycast_hit_table(ctx, Some(h), &state.mts.entity_mt)?;
                    out.set(ctx, (i + 1) as i64, Value::Table(row))
                        .map_err(HostError::from)?;
                }
            }
            push_val(ctx, Value::Table(out))
        }
        12 => {
            // overlapSphere
            let ents = extract_vec3_arg(ctx, 2, &state.mts.keys)
                .and_then(|center| {
                    let radius = arg_f32(ctx, 3).filter(|&r| r >= 0.0)?;
                    let mask = parse_opt_mask_arg(ctx, 4)?;
                    Some(
                        state
                            .world
                            .borrow_mut()
                            .overlap_sphere(center, radius, mask),
                    )
                })
                .unwrap_or_default();
            push_entity_handle_list(ctx, ents, &state.mts.entity_mt)
        }
        _ => {
            // overlapAabb
            let keys = &state.mts.keys;
            let ents = extract_vec3_arg(ctx, 2, keys)
                .and_then(|min_v| {
                    let max_v = extract_vec3_arg(ctx, 3, keys)?;
                    let mask = parse_opt_mask_arg(ctx, 4)?;
                    Some(state.world.borrow_mut().overlap_aabb(min_v, max_v, mask))
                })
                .unwrap_or_default();
            push_entity_handle_list(ctx, ents, &state.mts.entity_mt)
        }
    }
}

fn scene_model(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    scene_op(ctx, 0)
}
fn scene_material(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    scene_op(ctx, 1)
}
fn scene_image(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    scene_op(ctx, 2)
}
fn scene_audio(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    scene_op(ctx, 3)
}
fn scene_set_environment(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    scene_op(ctx, 4)
}
fn scene_set_exposure(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    scene_op(ctx, 5)
}
fn scene_set_tone_mapping(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    scene_op(ctx, 6)
}
fn scene_set_background(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    scene_op(ctx, 7)
}
fn scene_set_shadows(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    scene_op(ctx, 8)
}
fn scene_stop_haptics(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    scene_op(ctx, 9)
}
fn scene_raycast(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    scene_op(ctx, 10)
}
fn scene_raycast_all(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    scene_op(ctx, 11)
}
fn scene_overlap_sphere(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    scene_op(ctx, 12)
}
fn scene_overlap_aabb(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    scene_op(ctx, 13)
}

fn scene_spawn(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    // Support `scene:spawn()`, `scene:spawn(opts)`, `scene:spawn(source)`, `scene:spawn(source, opts)`
    let arg2 = (ctx.top() >= 2).then(|| ctx.value(2)).transpose()?;
    let arg3 = (ctx.top() >= 3).then(|| ctx.value(3)).transpose()?;
    let (source_val, opts_val) = match (&arg2, &arg3) {
        (Some(Value::Table(t)), None) => {
            let is_src = matches!(
                tbl_get_opt_str(ctx, t, "_kind").as_deref(),
                Some("model" | "mesh")
            );
            if is_src {
                (arg2.as_ref(), None)
            } else {
                (None, arg2.as_ref())
            }
        }
        _ => (arg2.as_ref(), arg3.as_ref()),
    };
    let normalize = match opts_val {
        Some(Value::Table(opts)) => tbl_get_opt_bool(ctx, opts, "normalize").unwrap_or(false),
        _ => false,
    };
    let source = read_geometry_source(ctx, source_val, normalize);
    let h = state
        .world
        .borrow_mut()
        .spawn_entity(source)
        .map_err(host_err)?;

    if let Some(Value::Table(opts)) = opts_val {
        let pos_opt = tbl_get_val(ctx, opts, "position").and_then(|v| extract_vec3(ctx, &v));
        let rot_opt = tbl_get_val(ctx, opts, "rotation").and_then(|v| extract_quat(ctx, &v));
        let euler_opt = tbl_get_val(ctx, opts, "euler").and_then(|v| extract_vec3(ctx, &v));
        let scale_opt = tbl_get_val(ctx, opts, "scale").and_then(|v| extract_scale(ctx, &v));
        let mat_opt =
            tbl_get_val(ctx, opts, "material").and_then(|v| read_material_handle(ctx, &v));
        let tint_opt =
            tbl_get_val(ctx, opts, "tint").and_then(|v| extract_color_linear_rgba(ctx, &v));
        let vis_opt = tbl_get_opt_bool(ctx, opts, "visible");
        let cs_opt = tbl_get_opt_bool(ctx, opts, "castShadow");
        let rs_opt = tbl_get_opt_bool(ctx, opts, "receiveShadow");
        let col_opt = tbl_get_opt_str(ctx, opts, "collider");
        let layer_opt = tbl_get_val(ctx, opts, "layerMask")
            .and_then(|v| val_f64(Some(&v)))
            .or_else(|| tbl_get_val(ctx, opts, "layer").and_then(|v| val_f64(Some(&v))));
        let tag_opt = tbl_get_opt_str(ctx, opts, "tag");
        let parent_to_set =
            tbl_get_val(ctx, opts, "parent").and_then(|pv| read_entity_handle(ctx, &pv));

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
                w.material_binding_revision = w.material_binding_revision.wrapping_add(1);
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
    push_val(ctx, Value::Table(t))
}

fn scene_spawn_batch(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let src_val = ctx.value(2)?;
    let source = read_geometry_source(ctx, Some(&src_val), false);
    if matches!(source, EntityGeometrySource::Empty) {
        return Err(host_err("scene:spawnBatch expected ModelAsset3D or Mesh3D"));
    }
    let max_count = arg_f64_finite(ctx, 3)
        .ok_or_else(|| host_err("scene:spawnBatch expected maxCount"))?;
    if max_count <= 0.0 {
        return Err(host_err("scene:spawnBatch maxCount must be positive"));
    }
    let mut mat = None;
    let mut cast_shadow = true;
    let mut visible = true;
    if ctx.top() >= 4 && !ctx.arg_is_nil(4) {
        if let Some(mh) = read_material_handle_arg(ctx, 4, &state.mts.keys) {
            mat = Some(mh);
        } else if let Some(opts) = arg_opt_table(ctx, 4) {
            mat = tbl_get_val(ctx, &opts, "material").and_then(|mv| read_material_handle(ctx, &mv));
            if let Some(b) = tbl_get_opt_bool(ctx, &opts, "castShadow") {
                cast_shadow = b;
            }
            if let Some(b) = tbl_get_opt_bool(ctx, &opts, "visible") {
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
    push_val(ctx, Value::Table(t))
}

fn scene_add_light(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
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
    if let Some(desc) = arg_opt_table(ctx, 2) {
        if let Some(kind) = tbl_get_opt_str(ctx, &desc, "kind") {
            entry.kind = match kind.as_str() {
                "point" => Light3dKind::Point,
                "spot" => Light3dKind::Spot,
                "off" => Light3dKind::Off,
                _ => Light3dKind::Directional,
            };
        }
        if let Some(p) = tbl_get_val(ctx, &desc, "position").and_then(|v| extract_vec3(ctx, &v)) {
            entry.position = p;
        }
        if let Some(d) = tbl_get_val(ctx, &desc, "direction").and_then(|v| extract_vec3(ctx, &v)) {
            entry.direction = d;
        }
        if let Some(rgb) =
            tbl_get_val(ctx, &desc, "color").and_then(|v| extract_color_linear_rgb(ctx, &v))
        {
            entry.color = rgb;
        }
        if let Some(f) = tbl_get_opt_f32(ctx, &desc, "intensity") {
            entry.intensity = f.max(0.0);
        }
        if let Some(f) = tbl_get_opt_f32(ctx, &desc, "range") {
            entry.range = f.max(0.01);
        }
        if let Some(f) = tbl_get_opt_f32(ctx, &desc, "innerAngle") {
            entry.inner_angle_deg = f.clamp(0.1, 89.0);
        }
        if let Some(f) = tbl_get_opt_f32(ctx, &desc, "outerAngle") {
            entry.outer_angle_deg = f.clamp(entry.inner_angle_deg, 89.5);
        }
        if let Some(b) = tbl_get_opt_bool(ctx, &desc, "castShadow") {
            entry.cast_shadow = b;
        }
        if let Some(b) = tbl_get_opt_bool(ctx, &desc, "enabled") {
            entry.enabled = b;
        }
    }
    let h = state
        .world
        .borrow_mut()
        .add_light(entry)
        .map_err(host_err)?;
    let t = make_light_handle_table(ctx, h, &state.mts.light_mt).map_err(HostError::from)?;
    push_val(ctx, Value::Table(t))
}

fn scene_emit(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(name) = arg_string(ctx, 2) else {
        return Err(host_err("scene:emit expected event name string"));
    };
    let payload = match ctx.value(3)? {
        Value::Nil => ScriptEventPayload::None,
        Value::Number(n) => {
            let Some(f) = finite_f32(n) else {
                return Err(host_err(
                    "scene:emit numeric payload must be finite and representable as f32",
                ));
            };
            ScriptEventPayload::Number(f64::from(f))
        }
        Value::Integer(i) => {
            let Some(f) = finite_f32(i as f64) else {
                return Err(host_err(
                    "scene:emit numeric payload must be finite and representable as f32",
                ));
            };
            ScriptEventPayload::Number(f64::from(f))
        }
        Value::Boolean(b) => ScriptEventPayload::Bool(b),
        Value::String(s) => ScriptEventPayload::String(s.to_str(ctx).map_err(HostError::from)?),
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

#[inline(never)]
fn parse_raycast_args(
    ctx: &mut HostCtx<'_>,
    keys: &Scene3dKeys,
) -> Option<([f32; 3], [f32; 3], f32, u32)> {
    let origin = extract_vec3_arg(ctx, 2, keys)?;
    let dir = extract_vec3_arg(ctx, 3, keys)?;
    let max_dist = parse_opt_non_neg_f32_arg(ctx, 4, 1_000.0)?;
    let mask = parse_opt_mask_arg(ctx, 5)?;
    Some((origin, dir, max_dist, mask))
}

#[inline(never)]
fn make_raycast_hit_table(
    ctx: &mut HostCtx<'_>,
    hit: Option<super::RaycastHit>,
    entity_mt: &Table,
) -> Result<Table, HostError> {
    let t = ctx.create_table().map_err(HostError::from)?;
    let (is_hit, entity_val, point, normal, distance, tag) = match hit {
        Some(h) => {
            let ent = make_entity_handle_table(ctx, h.entity, entity_mt).map_err(HostError::from)?;
            (true, Value::Table(ent), h.point, h.normal, h.distance, h.tag)
        }
        None => (
            false,
            Value::Nil,
            [0.0; 3],
            [0.0, 1.0, 0.0],
            0.0,
            String::new(),
        ),
    };
    tbl_set_val(ctx, &t, "hit", Value::Boolean(is_hit)).map_err(HostError::from)?;
    tbl_set_val(ctx, &t, "entity", entity_val).map_err(HostError::from)?;
    tbl_set_val(ctx, &t, "point", Value::Vector(point)).map_err(HostError::from)?;
    tbl_set_val(ctx, &t, "normal", Value::Vector(normal)).map_err(HostError::from)?;
    tbl_set_val(ctx, &t, "distance", Value::Number(f64::from(distance))).map_err(HostError::from)?;
    tbl_set_str(ctx, &t, "tag", tag.as_str()).map_err(HostError::from)?;
    Ok(t)
}

#[inline(never)]
fn push_entity_handle_list(
    ctx: &mut HostCtx<'_>,
    ents: Vec<Entity3dHandle>,
    entity_mt: &Table,
) -> Result<usize, HostError> {
    let out = ctx.create_table().map_err(HostError::from)?;
    for (i, eh) in ents.into_iter().enumerate() {
        let t = make_entity_handle_table(ctx, eh, entity_mt).map_err(HostError::from)?;
        out.set(ctx, (i + 1) as i64, Value::Table(t))
            .map_err(HostError::from)?;
    }
    push_val(ctx, Value::Table(out))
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
        return push_val(ctx, Value::Nil);
    };
    let val = match field {
        SceneField::Width
        | SceneField::Height
        | SceneField::PixelRatio
        | SceneField::Time
        | SceneField::Dt => {
            let v = {
                let w = state.world.borrow();
                match field {
                    SceneField::Width => w.width,
                    SceneField::Height => w.height,
                    SceneField::PixelRatio => w.pixel_ratio,
                    SceneField::Time => w.elapsed_time,
                    _ => w.last_dt,
                }
            };
            Value::Number(f64::from(v))
        }
        SceneField::ReducedMotion => Value::Boolean(state.world.borrow().reduced_motion),
        SceneField::Camera => state
            .camera_table
            .borrow()
            .clone()
            .map_or(Value::Nil, Value::Table),
        SceneField::Other => {
            let methods = state.scene_methods.borrow().clone();
            if let Some(methods) = methods {
                let key = ctx.value(2)?;
                methods.raw_get(ctx, key).map_err(HostError::from)?
            } else {
                Value::Nil
            }
        }
    };
    push_val(ctx, val)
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
    set_init_val(vm, &mt, "__nux_scene3d", Value::UserData(receiver_marker))?;
    let index_fn = vm
        .create_fn("Scene3D.__index", scene_index)
        .map_err(vm_init_err)?;
    set_init_val(vm, &mt, "__index", Value::Function(index_fn))?;
    scene.set_metatable(vm, Some(&mt)).map_err(vm_init_err)?;
    Ok(scene)
}

// =========================================================================
// Global Constructors (`late`, `Vector`, `Color`, `Quat`, `Mat4`, `Mesh3D`)
// =========================================================================

fn global_late(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    push_val(ctx, Value::Nil)
}

fn global_vector_xy(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let x: f64 = ctx.get(1)?;
    let y: f64 = ctx.get(2)?;
    let t = ctx.create_table().map_err(HostError::from)?;
    tbl_set_val(ctx, &t, "x", Value::Number(x)).map_err(HostError::from)?;
    tbl_set_val(ctx, &t, "y", Value::Number(y)).map_err(HostError::from)?;
    push_val(ctx, Value::Table(t))
}

#[inline(never)]
fn arg_f64_or_get(ctx: &mut HostCtx<'_>, i: isize) -> Result<f64, HostError> {
    match ctx.arg_f64(i) {
        Some(v) => Ok(v),
        None => ctx.get::<f64>(i),
    }
}

#[inline(never)]
fn pack_color_argb(r: f64, g: f64, b: f64, a: f64) -> ColorInt {
    (((a.clamp(0.0, 255.0) as u32) & 0xff) << 24)
        | (((r.clamp(0.0, 255.0) as u32) & 0xff) << 16)
        | (((g.clamp(0.0, 255.0) as u32) & 0xff) << 8)
        | ((b.clamp(0.0, 255.0) as u32) & 0xff)
}

#[inline(never)]
fn global_color_op(ctx: &mut HostCtx<'_>, has_alpha: bool) -> Result<usize, HostError> {
    let r = arg_f64_or_get(ctx, 1)?;
    let g = arg_f64_or_get(ctx, 2)?;
    let b = arg_f64_or_get(ctx, 3)?;
    let a = if has_alpha {
        arg_f64_or_get(ctx, 4)?
    } else {
        255.0
    };
    push_val(ctx, Value::Number(f64::from(pack_color_argb(r, g, b, a))))
}

fn global_color_rgb(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    global_color_op(ctx, false)
}

fn global_color_rgba(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    global_color_op(ctx, true)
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
    push_val(ctx, Value::Number(f64::from(c)))
}

fn global_quat_identity(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    quat_op(ctx, 6)
}
fn global_quat_from_euler(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    quat_op(ctx, 7)
}
fn global_quat_from_axis_angle(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    quat_op(ctx, 8)
}
fn global_quat_look_rotation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    quat_op(ctx, 9)
}
fn global_quat_slerp(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    quat_op(ctx, 10)
}

fn global_mat4_identity(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mat4_op(ctx, 4)
}
fn global_mat4_trs(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mat4_op(ctx, 5)
}
fn global_mat4_from_translation(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mat4_op(ctx, 6)
}
fn global_mat4_from_scale(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mat4_op(ctx, 7)
}
fn global_mat4_from_rotation_x(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mat4_op(ctx, 8)
}
fn global_mat4_from_rotation_y(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mat4_op(ctx, 9)
}
fn global_mat4_from_rotation_z(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mat4_op(ctx, 10)
}
fn global_mat4_look_at(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mat4_op(ctx, 11)
}
fn global_mat4_perspective(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mat4_op(ctx, 12)
}
fn global_mat4_ortho(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    mat4_op(ctx, 13)
}

#[inline(never)]
fn push_procedural_mesh(
    ctx: &mut HostCtx<'_>,
    state: &Scene3dHostState,
    mesh: nux_model3d::bake::BakedMesh,
    bounds: nux_model3d::Bounds,
    dynamic: bool,
) -> Result<usize, HostError> {
    let handle = state
        .world
        .borrow_mut()
        .alloc_procedural_mesh(mesh, bounds, dynamic)
        .map_err(host_err)?;
    let t = make_mesh_handle_table(ctx, handle, &state.mts.mesh_mt).map_err(HostError::from)?;
    push_val(ctx, Value::Table(t))
}

#[inline(never)]
fn global_mesh_prim_op(ctx: &mut HostCtx<'_>, op: u8) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let (mesh, bounds) = match op {
        0 => {
            let w = arg_f32(ctx, 1).unwrap_or(1.0);
            let h = arg_f32(ctx, 2).unwrap_or(w);
            let d = arg_f32(ctx, 3).unwrap_or(w);
            primitive::build_box(w, h, d)
        }
        1 => {
            let radius = arg_f32(ctx, 1).unwrap_or(0.5);
            let segs = arg_f64_finite(ctx, 2).unwrap_or(24.0).clamp(3.0, 128.0) as u32;
            let rings = arg_f64_finite(ctx, 3).unwrap_or(16.0).clamp(2.0, 64.0) as u32;
            primitive::build_sphere(radius, segs, rings)
        }
        2 => {
            let w = arg_f32(ctx, 1).unwrap_or(1.0);
            let d = arg_f32(ctx, 2).unwrap_or(w);
            let sx = arg_f64_finite(ctx, 3).unwrap_or(1.0).clamp(1.0, 255.0) as u32;
            let sz = arg_f64_finite(ctx, 4).unwrap_or(1.0).clamp(1.0, 255.0) as u32;
            primitive::build_plane(w, d, sx, sz)
        }
        3 => {
            let rt = arg_f32(ctx, 1).unwrap_or(0.5);
            let rb = arg_f32(ctx, 2).unwrap_or(rt);
            let h = arg_f32(ctx, 3).unwrap_or(1.0);
            let segs = arg_f64_finite(ctx, 4).unwrap_or(24.0).clamp(3.0, 128.0) as u32;
            primitive::build_cylinder(rt, rb, h, segs)
        }
        _ => {
            let r = arg_f32(ctx, 1).unwrap_or(0.25);
            let h = arg_f32(ctx, 2).unwrap_or(1.0);
            let segs = arg_f64_finite(ctx, 3).unwrap_or(24.0).clamp(3.0, 128.0) as u32;
            primitive::build_capsule(r, h, segs)
        }
    };
    push_procedural_mesh(ctx, &state, mesh, bounds, false)
}

fn global_mesh_box(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    global_mesh_prim_op(ctx, 0)
}
fn global_mesh_sphere(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    global_mesh_prim_op(ctx, 1)
}
fn global_mesh_plane(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    global_mesh_prim_op(ctx, 2)
}
fn global_mesh_cylinder(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    global_mesh_prim_op(ctx, 3)
}
fn global_mesh_capsule(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    global_mesh_prim_op(ctx, 4)
}

fn global_mesh_from_data(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
    let state = host_state(ctx)?;
    let Some(desc) = arg_opt_table(ctx, 1) else {
        return Err(host_err("Mesh3D.fromData expected descriptor table"));
    };
    let pos_val: Value = desc.get(ctx, "positions").map_err(HostError::from)?;
    let positions = extract_vec3_list(ctx, &pos_val, MAX_PROCEDURAL_VERTICES)?;
    let idx_fmt = match tbl_get_val(ctx, &desc, "indexFormat") {
        Some(v) if !v.is_nil() => {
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
    let normals = match tbl_get_val(ctx, &desc, "normals") {
        Some(v) if !v.is_nil() => Some(extract_vec3_list(ctx, &v, MAX_PROCEDURAL_VERTICES)?),
        _ => None,
    };
    let uvs = match tbl_get_val(ctx, &desc, "uvs") {
        Some(v) if !v.is_nil() => Some(extract_vec2_list(ctx, &v, MAX_PROCEDURAL_VERTICES)?),
        _ => None,
    };
    let colors = match tbl_get_val(ctx, &desc, "colors") {
        Some(v) if !v.is_nil() => Some(extract_color_list(ctx, &v, MAX_PROCEDURAL_VERTICES)?),
        _ => None,
    };
    let dynamic = tbl_get_opt_bool(ctx, &desc, "dynamic").unwrap_or(false);
    let (mesh, bounds) = primitive::build_from_data(
        &positions,
        normals.as_deref(),
        uvs.as_deref(),
        colors.as_deref(),
        &indices,
    )
    .map_err(host_err)?;
    push_procedural_mesh(ctx, &state, mesh, bounds, dynamic)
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
    set_init_val(vm, globals, global_name, Value::Table(tbl))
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
    set_init_val(vm, &globals, "late", Value::Function(late_fn))?;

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

        let inputs = SharedStringMap::new();
        let slot_videos = SharedStringMap::new();
        let mut state = Scene3dVmState::instantiate(
            "host_binding_tests.luau",
            &bc,
            &inputs,
            &slot_videos,
            Rc::clone(&world),
            Rc::new(Cell::new(1_000_000)),
            None,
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

    fn settle_gc(vm: &mut Vm) {
        for _ in 0..32 {
            if vm.gc_step_kb(1024) {
                break;
            }
        }
        for _ in 0..32 {
            if vm.gc_step_kb(1024) {
                break;
            }
        }
    }

    #[test]
    fn quat_userdata_api_parity_and_plain_table_fallback() {
        let registry = Rc::new(RefCell::new(super::super::Scene3dAssetRegistry::default()));
        {
            let mut reg = registry.borrow_mut();
            let shader = super::super::RegisteredShaderAsset {
                asset_id: 11,
                name: "quat_shader".to_owned(),
                artifact_bytes: std::sync::Arc::from([] as [u8; 0]),
                provenance: None,
                interface: nux_render_api::ShaderInterface {
                    hook_kind: nux_render_api::ShaderHookKind::Material3d,
                    geometry: nux_render_api::ShaderGeometryKind::Quad,
                    reads: nux_render_api::ShaderReadFlags::default(),
                    ubo_size: 48,
                    fields: vec![
                        nux_render_api::UniformField {
                            name: "u_rot".to_owned(),
                            kind: nux_render_api::UniformFieldKind::Vec4,
                            byte_offset: 0,
                            byte_size: 16,
                            default: None,
                            range: None,
                        },
                        nux_render_api::UniformField {
                            name: "u_vec2".to_owned(),
                            kind: nux_render_api::UniformFieldKind::Vec2,
                            byte_offset: 16,
                            byte_size: 8,
                            default: None,
                            range: None,
                        },
                        nux_render_api::UniformField {
                            name: "u_vec3".to_owned(),
                            kind: nux_render_api::UniformFieldKind::Vec3,
                            byte_offset: 32,
                            byte_size: 12,
                            default: None,
                            range: None,
                        },
                    ],
                    textures: Vec::new(),
                    passes: Vec::new(),
                    material_flags: nux_render_api::Material3dFlags::default(),
                },
            };
            reg.shaders_by_id.insert(11, shader);
            reg.shader_names.insert("quat_shader".to_owned(), 11);
        }

        let world = Rc::new(RefCell::new(Scene3dWorld::new(
            NodeIdx::NONE,
            Rc::clone(&registry),
            Rc::new(Cell::new(1)),
        )));
        let bc = compile(
            r#"
            return function(scene)
                local function approx(a, b, eps)
                    return math.abs(a - b) <= (eps or 1e-4)
                end

                -- 1. Construction, typeof/type, identity equality, immutability, readonly mt.
                local id = Quat.identity()
                assert(typeof(id) == "Quat", "typeof(Quat) must be Quat")
                assert(type(id) == "userdata", "Quat must be backed by userdata")
                assert(id == id, "Quat must equal itself")
                assert(id ~= Quat.identity(), "distinct Quat instances preserve reference inequality")
                assert(id.x == 0 and id.y == 0 and id.z == 0 and id.w == 1, "identity direct fields")

                -- Dynamic GETTABLE indexing (__index) & unknown fields.
                local kx, ky, kz, kw = "x", "y", "z", "w"
                assert(id[kx] == 0 and id[ky] == 0 and id[kz] == 0 and id[kw] == 1, "dynamic __index")
                assert(id.unknownField == nil and id[1] == nil, "unknown keys return nil")

                local ok_write = pcall(function() id.x = 2 end)
                assert(not ok_write, "Quat userdata must be immutable")
                local ok_mt_tamper = pcall(function() getmetatable(id).__mul = nil end)
                assert(not ok_mt_tamper, "Quat metatable must be readonly")
                local ok_missing_method = pcall(function() id:doesNotExist() end)
                assert(not ok_missing_method, "missing Quat method must error")

                -- 2. Constructors & methods via __namecall (:) and __index (.) and __mul (*).
                local qy = Quat.fromAxisAngle(vector.create(0, 1, 0), math.pi / 2)
                local qy_euler = Quat.fromEuler(0, math.pi / 2, 0)
                local qy_euler_vec = Quat.fromEuler(vector.create(0, math.pi / 2, 0))
                assert(approx(qy.y, qy_euler.y) and approx(qy.w, qy_euler.w), "fromEuler scalars")
                assert(approx(qy.y, qy_euler_vec.y) and approx(qy.w, qy_euler_vec.w), "fromEuler vec3")

                local q_look = Quat.lookRotation(vector.create(0, 0, -1), vector.create(0, 1, 0))
                assert(approx(q_look.w, 1.0) and approx(q_look.x, 0.0), "lookRotation forward -Z")

                local rv_mul = qy * vector.create(1, 0, 0)
                local rv_rot = qy:rotate(vector.create(1, 0, 0))
                local rv_dot = qy.rotate(qy, vector.create(1, 0, 0))
                assert(approx(rv_mul.x, 0) and approx(rv_mul.y, 0) and approx(rv_mul.z, -1), "Quat * vec3")
                assert(approx(rv_rot.z, -1) and approx(rv_dot.z, -1), "Quat:rotate / Quat.rotate")

                local qy2 = qy * qy
                local qy2_method = qy:mul(qy)
                local qy2_dot = qy.mul(qy, qy)
                assert(approx(qy2.y, 1.0) and approx(qy2.w, 0.0), "90deg * 90deg = 180deg")
                assert(approx(qy2_method.y, qy2.y) and approx(qy2_dot.y, qy2.y), ":mul / .mul parity")

                local q_inv = qy:inverse()
                local q_back = qy * q_inv
                assert(approx(math.abs(q_back.w), 1.0) and approx(q_back.y, 0.0), "q * q:inverse() == id")
                local q_norm = qy:normalize()
                assert(approx(q_norm.y, qy.y) and approx(q_norm.w, qy.w), "q:normalize()")

                local euler_rt = qy:toEuler()
                assert(approx(euler_rt.y, math.pi / 2, 1e-3), "q:toEuler()")
                local mat_rt = qy:toMatrix()
                local mat_p = mat_rt:transformPoint(vector.create(1, 0, 0))
                assert(approx(mat_p.x, 0) and approx(mat_p.z, -1), "q:toMatrix()")

                local q_half = Quat.slerp(id, qy2, 0.5)
                assert(approx(math.abs(q_half.y), math.sin(math.pi / 4)) and approx(math.abs(q_half.w), math.cos(math.pi / 4)), "Quat.slerp")

                -- Invalid operands & foreign userdata rejection.
                local foreign_ud = getmetatable(scene).__nux_scene3d
                assert(type(foreign_ud) == "userdata" and typeof(foreign_ud) ~= "Quat", "expected foreign userdata")
                assert(not pcall(function() return qy * "bad" end), "Quat * string must error")
                assert(not pcall(function() return qy * foreign_ud end), "Quat * foreign userdata must error")
                assert(not pcall(function() return vector.create(1, 0, 0) * qy end), "vec3 * Quat must error")

                -- 3. Passing Quat userdata through Entity3D, spawn opts, Camera3D, Batch, Mat4, Material3D.
                local mesh = Mesh3D.box(1, 1, 1)
                local e1 = scene:spawn(mesh, { rotation = qy })
                local r1 = e1:rotation()
                assert(typeof(r1) == "Quat" and approx(r1.y, qy.y) and approx(r1.w, qy.w), "spawn opts Quat userdata")

                e1:setRotation(qy2)
                e1:setRotation(foreign_ud) -- must be ignored, not overwrite
                local r2 = e1:rotation()
                assert(approx(r2.y, 1.0) and approx(r2.w, 0.0), "entity:setRotation Quat userdata + foreign ud guard")

                scene.camera:setRotation(qy)
                local cam_r = scene.camera:rotation()
                assert(typeof(cam_r) == "Quat" and approx(cam_r.y, qy.y) and approx(cam_r.w, qy.w), "camera rotation Quat userdata")

                local batch = scene:spawnBatch(mesh, 2)
                batch:setCount(2)
                batch:setTransform(0, vector.create(1, 2, 3), qy, 1)

                local trs = Mat4.trs(vector.create(10, 0, 0), qy, 1)
                local tp = trs:transformPoint(vector.create(1, 0, 0))
                assert(approx(tp.x, 10) and approx(tp.y, 0) and approx(tp.z, -1), "Mat4.trs with Quat userdata")

                local mat = scene:material("quat_shader")
                mat:set("u_rot", qy)
                mat:set("u_vec2", qy)
                mat:set("u_vec3", qy)

                -- 4. Plain { x, y, z, w } tables (unnormalized, numeric-string, proxy) still work everywhere.
                local plain_unnorm = { x = 0, y = 2, z = 0, w = 2 }
                local q_from_plain_mul = qy * plain_unnorm
                assert(typeof(q_from_plain_mul) == "Quat" and approx(q_from_plain_mul.y, 1.0), "Quat * plain table")
                local q_plain_lhs = plain_unnorm * qy
                assert(typeof(q_plain_lhs) == "Quat" and approx(q_plain_lhs.y, 1.0), "plain table * Quat")
                local q_slerp_plain = Quat.slerp({ x = 0, y = 0, z = 0, w = 1 }, plain_unnorm, 1.0)
                assert(approx(q_slerp_plain.y, qy.y) and approx(q_slerp_plain.w, qy.w), "Quat.slerp plain tables")

                local proxy_quat = setmetatable({ x = 0, y = 1, z = 0 }, { __index = { w = 0 } })
                local e2 = scene:spawn(mesh, { rotation = proxy_quat })
                local r_proxy = e2:rotation()
                assert(approx(r_proxy.y, 1.0) and approx(r_proxy.w, 0.0), "spawn opts proxy quat")

                e2:setRotation({ x = "1", y = 0, z = 0, w = 0 })
                local r_str = e2:rotation()
                assert(approx(r_str.x, 1.0) and approx(r_str.w, 0.0), "setRotation numeric-string quat")

                -- Non-finite plain table must be rejected cleanly without overwriting rotation.
                e2:setRotation({ x = 0 / 0, y = 0, z = 0, w = 1 })
                local r_still = e2:rotation()
                assert(approx(r_still.x, 1.0) and approx(r_still.w, 0.0), "NaN quat table must be rejected")

                batch:setTransform(1, vector.create(0, 0, 0), plain_unnorm, 1)
                scene.camera:setRotation(plain_unnorm)
                local cam_plain = scene.camera:rotation()
                assert(approx(cam_plain.y, qy.y) and approx(cam_plain.w, qy.w), "camera setRotation plain table")

                local trs_plain = Mat4.trs(vector.create(0, 0, 0), plain_unnorm, 1)
                local tp_plain = trs_plain:transformPoint(vector.create(1, 0, 0))
                assert(approx(tp_plain.x, 0) and approx(tp_plain.z, -1), "Mat4.trs plain table")

                return {
                    update = function() end,
                }
            end
            "#,
        );

        let inputs = SharedStringMap::new();
        let slot_videos = SharedStringMap::new();
        let mut state = Scene3dVmState::instantiate(
            "quat_parity.luau",
            &bc,
            &inputs,
            &slot_videos,
            Rc::clone(&world),
            Rc::new(Cell::new(1_000_000)),
            None,
            None,
        )
        .expect("quat parity script must succeed");
        state.call_update(&world).expect("update must succeed");

        let w = world.borrow();
        let expected_qy = quat::from_axis_angle([0.0, 1.0, 0.0], std::f32::consts::FRAC_PI_2);
        match w.materials[0].uniform_values.get("u_rot") {
            Some(ShaderUniformValue::Vec4(v)) => {
                for i in 0..4 {
                    assert!(
                        (v[i] - expected_qy[i]).abs() < 1e-5,
                        "u_rot[{i}] mismatch: {} vs {}",
                        v[i],
                        expected_qy[i]
                    );
                }
            }
            other => panic!("expected Vec4 uniform for Quat userdata, got {other:?}"),
        }
        match w.materials[0].uniform_values.get("u_vec2") {
            Some(ShaderUniformValue::Vec2(v)) => {
                assert!(
                    (v[0] - expected_qy[0]).abs() < 1e-5 && (v[1] - expected_qy[1]).abs() < 1e-5,
                    "u_vec2 mismatch: {v:?} vs {:?}",
                    &expected_qy[0..2]
                );
            }
            other => panic!("expected Vec2 uniform for Quat userdata, got {other:?}"),
        }
        match w.materials[0].uniform_values.get("u_vec3") {
            Some(ShaderUniformValue::Vec3(v)) => {
                for i in 0..3 {
                    assert!(
                        (v[i] - expected_qy[i]).abs() < 1e-5,
                        "u_vec3[{i}] mismatch: {} vs {}",
                        v[i],
                        expected_qy[i]
                    );
                }
            }
            other => panic!("expected Vec3 uniform for Quat userdata, got {other:?}"),
        }
    }

    #[test]
    fn quat_userdata_reduces_luau_gc_footprint_and_churn() {
        let registry = Rc::new(RefCell::new(super::super::Scene3dAssetRegistry::default()));
        let world = Rc::new(RefCell::new(Scene3dWorld::new(
            NodeIdx::NONE,
            Rc::clone(&registry),
            Rc::new(Cell::new(1)),
        )));
        let bc = compile(
            r#"
            return function(scene)
                local batch = scene:spawnBatch(Mesh3D.box(1, 1, 1), 128)
                batch:setCount(128)
                local ent = scene:spawn(Mesh3D.box(1, 1, 1))
                local axisY = vector.create(0, 1, 0)
                local axisX = vector.create(1, 0, 0)
                local keep_tables = table.create(1000)
                local keep_quats = table.create(1000)
                local mode = 0
                local t = 0
                return {
                    update = function(self)
                        mode += 1
                        if mode == 1 then
                            for i = 1, 1000 do
                                keep_tables[i] = { x = 0, y = 0, z = 0, w = 1 }
                            end
                        elseif mode == 2 then
                            for i = 1, 1000 do
                                keep_tables[i] = nil
                            end
                        elseif mode == 3 then
                            for i = 1, 1000 do
                                keep_quats[i] = Quat.fromEuler(0.1, i * 0.001, 0.2)
                            end
                        elseif mode == 4 then
                            for i = 1, 1000 do
                                keep_quats[i] = nil
                            end
                        end
                    end,
                    advance = function(self, dt)
                        t += dt
                        local acc = 0
                        for i = 0, 127 do
                            local a = t + i * 0.05
                            local q1 = Quat.fromEuler(a * 0.3, a, a * 0.2)
                            local q2 = Quat.fromAxisAngle(axisY, a * 0.5)
                            local q3 = q1 * q2
                            local q4 = Quat.slerp(q1, q3, 0.5)
                            acc += q4.x + q4.y + q4.z + q4.w
                            batch:setTransform(i, vector.create(i * 0.1, 0, 0), q4, 1)
                        end
                        local base = Quat.fromAxisAngle(axisX, t)
                        ent:setRotation(base:mul(Quat.fromEuler(0, t, 0)))
                        local cur = ent:rotation()
                        assert(cur.x == cur.x and acc == acc)
                        return true
                    end,
                }
            end
            "#,
        );

        let inputs = SharedStringMap::new();
        let slot_videos = SharedStringMap::new();
        let mut state = Scene3dVmState::instantiate(
            "quat_bench.luau",
            &bc,
            &inputs,
            &slot_videos,
            Rc::clone(&world),
            Rc::new(Cell::new(10_000_000)),
            None,
            None,
        )
        .expect("bench instantiate");

        settle_gc(&mut state.vm);
        let mem0 = state.vm.used_memory();
        state.call_update(&world).expect("alloc tables");
        let table_bytes = state.vm.used_memory().saturating_sub(mem0);

        state.call_update(&world).expect("clear tables");
        settle_gc(&mut state.vm);

        let mem1 = state.vm.used_memory();
        state.call_update(&world).expect("alloc quats");
        let quat_bytes = state.vm.used_memory().saturating_sub(mem1);

        // 1,000 compact `[f32; 4]` userdata charge 56 KB vs 224 KB for 4-field
        // Luau hash tables (4x reduction, 75% less VM GC pressure).
        assert!(
            quat_bytes > 0 && quat_bytes * 3 <= table_bytes,
            "expected Quat userdata heap footprint ({quat_bytes} B) to be <= 1/3 of 4-field Luau tables ({table_bytes} B)"
        );

        state.call_update(&world).expect("clear quats");
        settle_gc(&mut state.vm);

        let mut gc_drops = 0usize;
        let mut prev_mem = state.vm.used_memory();
        for _ in 0..120 {
            let _ = state.call_advance(1.0 / 60.0, &world).expect("advance");
            let cur = state.vm.used_memory();
            if cur < prev_mem {
                gc_drops += 1;
            }
            prev_mem = cur;
        }
        // Baseline 4-field Luau tables triggered ~106 GC drops over these 120
        // frames; compact `[f32; 4]` userdata drops that to ~27.
        assert!(
            gc_drops <= 45,
            "expected Quat userdata tight loop to trigger far fewer GC sweeps than tables (got {gc_drops} drops over 120 frames)"
        );
    }
}
